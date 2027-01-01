//! Karsi tarafin soyledigi adreslere korlemesine gidilmez (SSRF).
//! Baglanacagimiz adresi karsidaki yazar: araci sunucu diye evdeki modemin ya da bu PC'deki bir servisin
//! adresini verebilir, biz de oraya istek atardik. Araci yalnizca iroh'un kendi sunuculari olabilir.
use iroh::endpoint::Connection;
use std::sync::{Arc, Mutex};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayUrl, TransportAddr,
    address_lookup::{AddressLookup, AddressLookupBuilder, AddressLookupBuilderError, DnsAddressLookup, EndpointData, EndpointInfo, Error, Item, PkarrPublisher, PkarrResolver}};
use n0_future::{StreamExt, boxed::BoxStream};
use std::net::{IpAddr, SocketAddr};

/// Onaylanan kisinin verebilecegi en cok dogrudan adres.
const MAX_ADDRS: usize = 16;

fn relay_ok(u: &RelayUrl) -> bool {
    u.scheme() == "https" && u.port().is_none() && u.username().is_empty() && u.password().is_none()
        && u.path() == "/" && u.query().is_none() && u.fragment().is_none()
        && u.host_str().is_some_and(|h| h.trim_end_matches('.').ends_with(".relay.n0.iroh.link"))
}

/// Ev agi adresleri serbesttir: ayni evdeki iki bilgisayar dogrudan baglanir. Giden yalnizca sifreli
/// UDP tanisma paketidir. Bu PC'nin kendisi, yayin adresleri ve ayrilmis adresler yasaktir.
fn ip_ok(a: &SocketAddr) -> bool {
    a.port() >= 1024 && match a.ip().to_canonical() {
        IpAddr::V4(i) => !(i.is_loopback() || i.is_unspecified() || i.is_multicast() || i.is_broadcast() || i.is_link_local() || i.octets()[0] == 0),
        IpAddr::V6(i) => !(i.is_loopback() || i.is_unspecified() || i.is_multicast() || i.is_unicast_link_local()),
    }
}

/// Karsidan gelen adresin guvenli kismi.
pub fn clean(a: EndpointAddr) -> EndpointAddr {
    let ok = a.addrs.into_iter().filter(|t| match t {
        TransportAddr::Relay(u) => relay_ok(u),
        TransportAddr::Ip(i) => ip_ok(i),
        _ => false,
    });
    EndpointAddr { id: a.id, addrs: ok.take(MAX_ADDRS).collect() }
}

/// Kimlikten adres bulma: cevabi da karsi taraf yayinlar. Yalnizca taninan aracilar alinir.
#[derive(Debug)]
struct Safe<T>(T);
#[derive(Debug)]
struct SafeLookup<T>(T);

impl<T: AddressLookupBuilder> AddressLookupBuilder for Safe<T> {
    fn into_address_lookup(self, ep: &Endpoint) -> Result<impl AddressLookup, AddressLookupBuilderError> {
        Ok(SafeLookup(self.0.into_address_lookup(ep)?))
    }
}

impl<T: AddressLookup> AddressLookup for SafeLookup<T> {
    fn resolve(&self, id: EndpointId) -> Option<BoxStream<Result<Item, Error>>> {
        Some(Box::pin(self.0.resolve(id)?.map(|r| r.map(|i| strip(&i)))))
    }
}

fn strip(i: &Item) -> Item {
    let ok = i.endpoint_info().relay_urls().filter(|u| relay_ok(u)).take(1).cloned().map(TransportAddr::Relay).collect();
    Item::new(EndpointInfo::from_parts(i.endpoint_id(), EndpointData::new(ok)), i.provenance(), i.last_updated())
}

/// presets::N0'dan iki farki var: gelen cevaplar suzulur ve modemden kapi istenmez (UPnP, PCP, NAT-PMP).
/// Internete acik kalan bir kapi taramalarda gorunur; iki taraf onsuz da dogrudan bulusabilir.
pub fn base() -> iroh::endpoint::Builder {
    Endpoint::builder(iroh::endpoint::presets::N0).clear_address_lookup().portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
        .address_lookup(PkarrPublisher::n0_dns())
        .address_lookup(Safe(PkarrResolver::n0_dns()))
        .address_lookup(Safe(DnsAddressLookup::n0_dns()))
}

/// Henuz iceri alinmamis baglantilar. Yer dolunca yeni gelen geri cevrilmez, en eski bekleyen cikarilir:
/// susup yer tutanlar arkadaslarin kapiyi calmasini engelleyemez.
#[derive(Default, Clone)]
pub struct Lobby(Arc<Mutex<Vec<Connection>>>);
const SEATS: usize = 8;
const SEATS_EACH: usize = 2;

impl Lobby {
    /// `Seat` birakilinca yer bosalir; cikarilma yalnizca yerdeyken olur.
    pub fn sit(&self, c: &Connection) -> Seat {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mine = |x: &Connection| x.remote_id() == c.remote_id();
        let out = if all.iter().filter(|x| mine(x)).count() >= SEATS_EACH { all.iter().position(mine) } else { (all.len() >= SEATS).then_some(0) };
        if let Some(i) = out {
            all.remove(i).close(0u8.into(), b"yer yok");
        }
        all.push(c.clone());
        Seat(self.clone(), c.stable_id())
    }
}

pub struct Seat(Lobby, usize);
impl Drop for Seat {
    fn drop(&mut self) {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|c| c.stable_id() != self.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, time::Duration};

    fn relay(s: &str) -> RelayUrl { s.parse().unwrap() }

    #[test]
    fn only_known_relays_and_usable_ips() {
        for u in iroh::defaults::prod::default_relay_map().urls::<Vec<_>>() {
            assert!(relay_ok(&u), "kendi aracimiz reddedildi: {u}");
        }
        for u in ["http://use1-1.relay.n0.iroh.link./", "https://use1-1.relay.n0.iroh.link:8443/", "https://192.168.1.1/", "https://localhost/", "https://relay.n0.iroh.link.kotu.com/", "https://a@use1-1.relay.n0.iroh.link/", "https://kotu-relay.n0.iroh.link/", "https://169.254.169.254/"] {
            assert!(!relay_ok(&relay(u)), "{u}");
        }
        for (a, ok) in [("192.168.1.20:50000", true), ("88.1.2.3:41000", true), ("[2a02::5]:41000", true), ("192.168.1.1:80", false), ("127.0.0.1:50000", false), ("[::1]:50000", false), ("[::ffff:127.0.0.1]:50000", false),
            ("0.0.0.0:50000", false), ("169.254.169.254:50000", false), ("224.0.0.1:50000", false), ("255.255.255.255:50000", false), ("[fe80::1]:50000", false)] {
            assert_eq!(ip_ok(&a.parse().unwrap()), ok, "{a}");
        }
        let id = iroh::SecretKey::generate().public();
        let many = (0..200u16).map(|i| TransportAddr::Ip(SocketAddr::from(([10, 0, 0, 1], 2000 + i))));
        assert_eq!(clean(EndpointAddr::from_parts(id, many)).addrs.len(), MAX_ADDRS);
    }

    /// Karsi taraf kendi kimligi icin yanlis araci yayinlarsa adres aramasindan o gecmez.
    #[test]
    fn lookup_answer_is_stripped() {
        let id = iroh::SecretKey::generate().public();
        let good = relay("https://euc1-1.relay.n0.iroh.link./");
        let all = vec![TransportAddr::Relay(relay("https://192.168.1.1/")), TransportAddr::Relay(good.clone()), TransportAddr::Ip("192.168.1.1:5000".parse().unwrap())];
        let i = strip(&Item::new(EndpointInfo::from_parts(id, EndpointData::new(all)), "deneme", None));
        assert_eq!((i.endpoint_info().relay_urls().collect::<Vec<_>>(), i.endpoint_info().ip_addrs().count()), (vec![&good], 0));
    }

    /// Araci diye bu PC'deki bir servis gosterilir. Suzulmeden istek gider, suzulunce gitmez.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn peer_cannot_make_us_call_a_local_service() {
        let hit = |filter: bool| async move {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.set_nonblocking(true).unwrap();
            let bad = EndpointAddr::new(iroh::SecretKey::generate().public()).with_relay_url(relay(&format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port())));
            let ep = base().bind().await.unwrap();
            let to = if filter { clean(bad) } else { bad };
            let _ = tokio::time::timeout(Duration::from_secs(5), ep.connect(to, b"x")).await;
            let got = l.accept().ok().map(|(mut s, _)| {
                let mut b = [0; 64];
                let _ = s.set_nonblocking(false).and_then(|_| s.set_read_timeout(Some(Duration::from_secs(1)))).and_then(|_| s.read(&mut b));
                String::from_utf8_lossy(&b).lines().next().unwrap_or("").to_string()
            });
            ep.close().await;
            got
        };
        let (open, shut) = tokio::join!(hit(false), hit(true));
        println!("  suzulmeden gelen istek: {open:?}, suzulunce: {shut:?}");
        assert!(open.is_some(), "deneme aciga ulasamadi, test bir sey gostermiyor");
        assert!(shut.is_none(), "karsi taraf bizi yerel servise baglatti");
    }
}
