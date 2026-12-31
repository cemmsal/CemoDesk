//! Ekran kartiyla H.264 (NVIDIA / AMD / Intel), Windows Media Foundation uzerinden.
//! Her adimda hata olursa cagiran taraf OpenH264'e doner.
use anyhow::{Context, Result, anyhow, bail};
use std::{mem::ManuallyDrop, time::{Duration, Instant}};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::{Com::*, Variant::*},
    },
    core::{GUID, Interface},
};

pub struct HwEnc {
    mft: IMFTransform,
    ev: IMFMediaEventGenerator,
    api: Option<ICodecAPI>,
    pub name: String,
    w: usize,
    h: usize,
    fps: u32,
    nv12: Vec<u8>,
    header: Vec<u8>,
    start: Instant,
    last: i64,
    /// Kodlayicinin istedigi, henuz verilmemis girdi / hazir cikti sayisi.
    want: u32,
    have: u32,
    empty: u32,
    /// Tek seferde birden fazla cikti geldiyse sirada bekleyenler.
    more: std::collections::VecDeque<Vec<u8>>,
    /// Deneme karelerinin ortanca suresi.
    pub ms: f32,
    /// Doluysa kare karttan hic cikmaz (bkz. gpu.rs).
    gpu: Option<crate::gpu::Gpu>,
}

pub fn var(v: u32, boolean: bool) -> VARIANT {
    let mut x = VARIANT::default();
    unsafe {
        let i = &mut *x.Anonymous.Anonymous;
        if boolean {
            i.vt = VT_BOOL;
            i.Anonymous.boolVal = (v != 0).into();
        } else {
            i.vt = VT_UI4;
            i.Anonymous.ulVal = v;
        }
    }
    x
}

/// Is parcacigi basina bir kez.
pub fn com() {
    thread_local!(static ON: () = unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); });
    ON.with(|_| ());
}

/// Surec boyunca acik kalir; her kodlayicida sayac artmasin.
pub fn mf() -> bool {
    com();
    static MF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MF.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.is_ok())
}

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

impl HwEnc {
    pub fn new(w: usize, h: usize, bps: u32, fps: u32) -> Result<Self> {
        Self::find(w, h, bps, fps, None)
    }
    /// Kodlayici bu kartin dokularini dogrudan okur. Baska kartin kodlayicisi acilmaz, sonrakine gecilir.
    pub fn on(g: &crate::gpu::Gpu, w: usize, h: usize, bps: u32, fps: u32) -> Result<Self> {
        Self::find(w, h, bps, fps, Some(g))
    }
    fn find(w: usize, h: usize, bps: u32, fps: u32, gpu: Option<&crate::gpu::Gpu>) -> Result<Self> {
        if !mf() {
            bail!("Media Foundation acilmadi");
        }
        unsafe {
            let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
            let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
            MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0), None, Some(&out), &mut list, &mut n)?;
            let all: Vec<IMFActivate> = (0..n as usize).filter_map(|i| std::ptr::read(list.add(i))).collect();
            CoTaskMemFree(Some(list as *const _));
            let mut err = anyhow!("ekran kartinda H.264 kodlayici yok");
            for a in all {
                match Self::open(&a, w, h, bps, fps, gpu).and_then(|mut e| e.prove().map(|_| e)) {
                    Ok(e) => return Ok(e),
                    Err(e) => {
                        let _ = a.ShutdownObject();
                        err = e;
                    }
                }
            }
            Err(err)
        }
    }

    unsafe fn open(a: &IMFActivate, w: usize, h: usize, bps: u32, fps: u32, gpu: Option<&crate::gpu::Gpu>) -> Result<Self> {
        unsafe {
            let mut buf = [0u16; 128];
            let _ = a.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, None);
            let name = String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string();
            let mft: IMFTransform = a.ActivateObject()?;
            let at = mft.GetAttributes()?;
            at.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            let _ = at.SetUINT32(&MF_LOW_LATENCY, 1);
            if let Some(g) = gpu {
                if at.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                    bail!("kodlayici doku kabul etmiyor");
                }
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, g.mgr.as_raw() as usize).context("kart")?;
            }
            let api: Option<ICodecAPI> = mft.cast().ok();
            // Bir kodlayici bir ayari desteklemeyebilir; sonuc prove() ile denetlenir.
            let set = |id: &GUID, v, b| if let Some(c) = &api { let _ = c.SetValue(id, &var(v, b)); };
            set(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_CBR.0 as u32, false);
            set(&CODECAPI_AVEncCommonMeanBitRate, bps, false);
            set(&CODECAPI_AVEncCommonBufferSize, bps / 4, false);
            set(&CODECAPI_AVLowLatencyMode, 1, true);
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0, false);
            set(&CODECAPI_AVEncMPVGOPSize, fps * 600, false);
            let ty = |sub: &GUID| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w as u32, h as u32))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                Ok(t)
            };
            let o = ty(&MFVideoFormat_H264)?;
            o.SetUINT32(&MF_MT_AVG_BITRATE, bps)?;
            o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            mft.SetOutputType(0, &o, 0).context("cikti turu")?;
            mft.SetInputType(0, &ty(&MFVideoFormat_NV12)?, 0).context("girdi turu")?;
            let ev = mft.cast()?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let mut e = Self { mft, ev, api, name, w, h, fps, nv12: Vec::new(), header: vec![], start: Instant::now(), last: -1, want: 0, have: 0, empty: 0, more: Default::default(), ms: 0.0, gpu: gpu.cloned() };
            e.read_header();
            Ok(e)
        }
    }

    /// Kisa deneme: kare basina bir cikti geliyor ve bizim cozucumuz aciyor mu?
    fn prove(&mut self) -> Result<()> {
        // Karsida eski surum olabilir: onun cozucusuyle dene.
        let mut dec = crate::dec::Dec::soft()?;
        let img: Vec<u8> = (0..self.w * self.h).flat_map(|i| [(i % self.w / 8) as u8, 90, (i / self.w / 8) as u8, 255]).collect();
        let mut via = match self.gpu.clone() {
            Some(g) => Some((g.texture(self.w, self.h, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Some(&img))?, crate::gpu::Conv::new(&g, (self.w, self.h), (self.w, self.h))?)),
            None => None,
        };
        let mut one = |e: &mut Self| match &mut via {
            Some((t, c)) => e.encode_tex(&c.run(t)?),
            None => e.encode(&img),
        };
        let mut ok = false;
        let mut took = vec![];
        for _ in 0..5 {
            let t = Instant::now();
            let d = one(self)?;
            took.push(t.elapsed().as_secs_f32() * 1e3);
            if d.is_empty() {
                bail!("kodlayici kareyi bekletiyor");
            }
            ok |= dec.push(&d)? && dec.size() == [self.w, self.h];
        }
        took.sort_by(f32::total_cmp);
        self.ms = took[took.len() / 2];
        if !ok {
            bail!("cikti cozulemedi");
        }
        // Istenen tam kare, oncekileri gormemis bir cozucude acilmali: izleyen denemeyi gormedi.
        self.keyframe();
        let d = one(self)?;
        if !crate::dec::Dec::soft()?.push(&d)? {
            bail!("tam kare istegi calismiyor");
        }
        self.keyframe();
        Ok(())
    }

    fn read_header(&mut self) {
        unsafe {
            if let Ok(t) = self.mft.GetOutputCurrentType(0) && let Ok(n) = t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) {
                let mut b = vec![0u8; n as usize];
                if t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut b, None).is_ok() {
                    self.header = b;
                }
            }
        }
    }

    /// Olaylari topla; `f` saglanana ya da sure dolana kadar bekle.
    fn pump(&mut self, limit: Duration, f: impl Fn(&Self) -> bool) -> Result<bool> {
        let t = Instant::now();
        loop {
            match unsafe { self.ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => unsafe {
                    e.GetStatus()?.ok()?;
                    match MF_EVENT_TYPE(e.GetType()? as i32) {
                        x if x == METransformNeedInput => self.want += 1,
                        x if x == METransformHaveOutput => self.have += 1,
                        _ => {}
                    }
                    continue;
                },
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {}
                Err(e) => return Err(e.into()),
            }
            if f(self) {
                return Ok(true);
            }
            if t.elapsed() > limit {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_micros(300));
        }
    }

    pub fn encode(&mut self, bgra: &[u8]) -> Result<Vec<u8>> {
        if bgra.len() != self.w * self.h * 4 {
            bail!("goruntu boyutu");
        }
        to_nv12(bgra, self.w, self.h, &mut self.nv12);
        self.encode_nv12()
    }

    /// Hazir NV12: baska kartta kucultulup okunan goruntu (bkz. gpu::Reader).
    pub fn encode_with(&mut self, fill: impl FnOnce(&mut Vec<u8>) -> Result<()>) -> Result<Vec<u8>> {
        fill(&mut self.nv12)?;
        if self.nv12.len() != self.w * self.h * 3 / 2 {
            bail!("goruntu boyutu");
        }
        self.encode_nv12()
    }

    fn encode_nv12(&mut self) -> Result<Vec<u8>> {
        unsafe {
            let b = MFCreateMemoryBuffer(self.nv12.len() as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(self.nv12.as_ptr(), p, self.nv12.len());
            b.Unlock()?;
            b.SetCurrentLength(self.nv12.len() as u32)?;
            self.feed(&b)
        }
    }

    /// Karttaki NV12 doku; `Gpu` ile acilmis kodlayici ister.
    pub fn encode_tex(&mut self, t: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D) -> Result<Vec<u8>> {
        unsafe {
            let b = MFCreateDXGISurfaceBuffer(&windows::Win32::Graphics::Direct3D11::ID3D11Texture2D::IID, t, 0, false)?;
            b.SetCurrentLength((self.w * self.h * 3 / 2) as u32)?;
            self.feed(&b)
        }
    }

    fn feed(&mut self, b: &IMFMediaBuffer) -> Result<Vec<u8>> {
        if !self.pump(Duration::from_millis(300), |e| e.want > 0)? {
            bail!("ekran karti kodlayicisi yanit vermiyor");
        }
        unsafe {
            let s = MFCreateSample()?;
            s.AddBuffer(b)?;
            // 100 ns birimi; her kare oncekinden ileride olmali.
            let ts = (self.start.elapsed().as_nanos() as i64 / 100).max(self.last + 1);
            self.last = ts;
            s.SetSampleTime(ts)?;
            s.SetSampleDuration(10_000_000 / self.fps as i64)?;
            self.mft.ProcessInput(0, &s, 0)?;
        }
        self.want -= 1;
        if self.pump(Duration::from_millis(300), |e| e.have > 0)? {
            while self.have > 0 {
                self.have -= 1;
                let mut one = Vec::new();
                self.take(&mut one)?;
                if !one.is_empty() {
                    self.more.push_back(one);
                }
                self.pump(Duration::ZERO, |_| true)?;
            }
        }
        let out = self.more.pop_front().unwrap_or_default();
        self.empty = if out.is_empty() { self.empty + 1 } else { 0 };
        if self.empty > 5 {
            bail!("ekran karti goruntu uretmiyor");
        }
        Ok(out)
    }

    pub fn more(&mut self) -> Option<Vec<u8>> {
        self.more.pop_front()
    }

    fn take(&mut self, out: &mut Vec<u8>) -> Result<()> {
        unsafe {
            let info = self.mft.GetOutputStreamInfo(0)?;
            let own = if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max((self.w * self.h * 3 / 2) as u32))?)?;
                Some(s)
            } else {
                None
            };
            let mut b = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(own), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
            let mut st = 0;
            let r = self.mft.ProcessOutput(0, &mut b, &mut st);
            let s = ManuallyDrop::take(&mut b[0].pSample);
            drop(ManuallyDrop::take(&mut b[0].pEvents));
            match r {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let t = self.mft.GetOutputAvailableType(0, 0)?;
                    self.mft.SetOutputType(0, &t, 0)?;
                    self.read_header();
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
            let m = s.ok_or_else(|| anyhow!("bos cikti"))?.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            m.Lock(&mut p, None, Some(&mut n))?;
            let d = std::slice::from_raw_parts(p, n as usize);
            // Tam kare ayar bilgisi olmadan gelirse izleyen cozemez.
            let (idr, sps) = nal_kinds(d);
            if idr && !sps {
                out.extend_from_slice(&self.header);
            }
            out.extend_from_slice(d);
            m.Unlock()?;
            Ok(())
        }
    }

    pub fn keyframe(&mut self) {
        if let Some(c) = &self.api {
            unsafe {
                let _ = c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &var(1, false));
            }
        }
    }

    pub fn set_bitrate(&mut self, bps: u32) -> bool {
        self.api.as_ref().is_some_and(|c| unsafe {
            let _ = c.SetValue(&CODECAPI_AVEncCommonBufferSize, &var(bps / 4, false));
            c.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &var(bps, false)).is_ok()
        })
    }
}

impl Drop for HwEnc {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}

/// (tam kare var mi, ayar bilgisi var mi)
pub fn nal_kinds(d: &[u8]) -> (bool, bool) {
    let (mut idr, mut sps) = (false, false);
    for w in d.windows(4) {
        if w[..3] == [0, 0, 1] {
            idr |= w[3] & 31 == 5;
            sps |= w[3] & 31 == 7;
            if idr {
                break; // ayar bilgisi tam kareden once gelir
            }
        }
    }
    (idr, sps)
}

/// Ayni dongu, islemci destekliyorsa AVX2 ile derlenmis hali calisir (piksel dongulerinde birkac kat hizli).
macro_rules! fast {
    ($f:ident($($a:ident: $t:ty),*)) => {{
        #[target_feature(enable = "avx2")]
        fn wide($($a: $t),*) { $f($($a),*) }
        if std::is_x86_feature_detected!("avx2") { unsafe { wide($($a),*) } } else { $f($($a),*) }
    }};
}
pub(crate) use fast;

/// BT.601 sinirli aralik; OpenH264 yoluyla ayni renkler.
pub fn to_nv12(bgra: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    out.resize(w * h * 3 / 2, 0);
    let (ys, uvs) = out.split_at_mut(w * h);
    // Cift satirlik parcalar, 4 is parcacigi.
    let rows = (h / 2).div_ceil(4) * 2;
    std::thread::scope(|s| {
        for (i, (y, uv)) in ys.chunks_mut(rows * w).zip(uvs.chunks_mut(rows / 2 * w)).enumerate() {
            let src = &bgra[i * rows * w * 4..];
            s.spawn(move || fast!(nv12_rows(src: &[u8], w: usize, y: &mut [u8], uv: &mut [u8])));
        }
    });
}

#[inline(always)]
fn nv12_rows(src: &[u8], w: usize, y: &mut [u8], uv: &mut [u8]) {
    let split = |p: &[u8]| { let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as i32; (v & 255, v >> 8 & 255, v >> 16 & 255) };
    for (line, src) in y.chunks_exact_mut(w).zip(src.chunks_exact(w * 4)) {
        for (o, p) in line.iter_mut().zip(src.chunks_exact(4)) {
            let (b, g, r) = split(p);
            *o = ((25 * b + 129 * g + 66 * r + 128 + (16 << 8)) >> 8) as u8;
        }
    }
    for (line, two) in uv.chunks_exact_mut(w).zip(src.chunks_exact(w * 8)) {
        let (a, b) = two.split_at(w * 4);
        for ((o, a), b) in line.chunks_exact_mut(2).zip(a.chunks_exact(8)).zip(b.chunks_exact(8)) {
            let (p, q, r, s) = (split(&a[..4]), split(&a[4..]), split(&b[..4]), split(&b[4..]));
            let (bl, g, rd) = ((p.0 + q.0 + r.0 + s.0 + 2) >> 2, (p.1 + q.1 + r.1 + s.1 + 2) >> 2, (p.2 + q.2 + r.2 + s.2 + 2) >> 2);
            o[0] = ((112 * bl - 74 * g - 38 * rd + 128 + (128 << 8)) >> 8) as u8;
            o[1] = ((112 * rd - 94 * g - 18 * bl + 128 + (128 << 8)) >> 8) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn colours_survive() {
        // Duz renkler NV12'ye gidip gelince ayni kalmali; siniri asan deger tasmamali.
        for c in [[0u8, 0, 0], [255, 255, 255], [255, 0, 0], [0, 255, 0], [0, 0, 255], [30, 120, 200]] {
            let (w, h) = (34, 18);
            let src: Vec<u8> = (0..w * h).flat_map(|_| [c[2], c[1], c[0], 255]).collect();
            let mut nv = vec![];
            super::to_nv12(&src, w, h, &mut nv);
            for p in crate::dec::nv12_pixels(&nv, w, h) {
                assert!(p.to_array().iter().zip(&c).all(|(a, b)| a.abs_diff(*b) < 5), "{c:?} -> {p:?}");
            }
        }
    }
}
