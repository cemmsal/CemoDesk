//! CemoDesk telefon cekirdegi. Asagidaki dosyalar PC programininkiyle aynidir, kopyasi yoktur:
//! onay, sifre, numara ve IP gizleme iki tarafta da tek yerden degisir.
#[path = "../../../src/code.rs"]
#[allow(dead_code)]
mod code;
#[path = "../../../src/jitter.rs"]
#[allow(dead_code)]
mod jitter;
#[path = "../../../src/fast.rs"]
#[allow(dead_code)]
mod fast;
#[path = "../../../src/proto.rs"]
#[allow(dead_code)]
mod proto;
#[path = "../../../src/safe.rs"]
mod safe;

/// PC'de pano.rs'ten gelen tek sayi: en buyuk mesaj boyu iki tarafta ayni olmali.
mod clip {
    pub const MAX_TEXT: usize = 200 * 1024;
}

mod update {
    pub fn mismatch() -> &'static str {
        "Sürümleriniz farklı. Telefondaki ve bilgisayardaki CemoDesk'i güncelleyin."
    }
}

/// PC'deki net.rs'in, ortak dosyalarin kullandigi kadari.
mod net {
    use iroh::{SecretKey, endpoint::QuicTransportConfig};
    use std::{sync::Mutex, time::Duration};

    pub const APPROVAL_SECS: u64 = 60;

    #[derive(Default)]
    pub struct Shared {
        pub spare: Mutex<Option<crate::fast::Fast>>,
    }
    impl Shared {
        pub fn relays(&self) -> bool { false }
    }

    pub fn builder(key: SecretKey) -> iroh::endpoint::Builder {
        let t = QuicTransportConfig::builder()
            .max_idle_timeout(Duration::from_secs(10).try_into().ok())
            .keep_alive_interval(Duration::from_secs(3))
            .default_path_max_idle_timeout(Duration::from_secs(9))
            .default_path_keep_alive_interval(Duration::from_secs(3))
            .build();
        crate::safe::base().secret_key(key).alpns(vec![crate::proto::ALPN.to_vec()]).transport_config(t)
    }
}

#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_vendor = "apple", test))]
mod ios;
#[cfg(any(target_os = "android", target_vendor = "apple", test))]
mod kopru;
pub mod el;
pub mod izle;
pub mod ses;
