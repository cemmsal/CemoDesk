//! Swift'in cagirdigi C islevleri; basligi mobil/ios/cemo.h.
use crate::kopru::{self, IZ};
use std::{ffi::{CStr, CString, c_char}, time::Duration};

unsafe fn metin(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

fn ver(s: String) -> *mut c_char {
    CString::new(s).map_or(std::ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_birak(p: *mut c_char) {
    if !p.is_null() { drop(unsafe { CString::from_raw(p) }) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_yeni_anahtar(p: *mut u8) {
    let k = crate::izle::yeni_anahtar();
    unsafe { std::ptr::copy_nonoverlapping(k.as_ptr(), p, 32) }
}

/// `anahtar` 32 bayt; yalnizca ad degisecekse bos olabilir.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_kur(anahtar: *const u8, takma: *const c_char, cihaz: *const c_char) -> bool {
    let k = if anahtar.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(anahtar, 32) } };
    unsafe { kopru::kur(k, &metin(takma), &metin(cihaz)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_baglan(hedef: *const c_char, sifre: *const c_char, nesil: u32) -> bool {
    let (h, s) = unsafe { (metin(hedef), metin(sifre)) };
    IZ.get().is_some_and(|i| i.baglan(&h, &s, nesil))
}

#[unsafe(no_mangle)]
pub extern "C" fn cemo_durum(surum: u64, ms: i32) -> *mut c_char {
    ver(IZ.get().map(|i| i.durum(surum, Duration::from_millis(ms.clamp(0, 5000) as u64))).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn cemo_olcum() -> *mut c_char {
    ver(IZ.get().and_then(|i| serde_json::to_string(&i.olcum()).ok()).unwrap_or_else(|| "{}".into()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_kare(p: *mut u8, n: usize, ms: i32) -> i64 {
    unsafe { kopru::kare(p, n, ms) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_ses(p: *mut i16, kare: i32) -> bool {
    unsafe { kopru::ses(p, kare.max(0) as usize) }
}

#[unsafe(no_mangle)]
pub extern "C" fn cemo_cozuldu(seq: u32) -> bool {
    IZ.get().is_some_and(|i| i.cozuldu(seq))
}

#[unsafe(no_mangle)]
pub extern "C" fn cemo_imlec() -> i64 {
    IZ.get().map_or(-1, |i| i.imlec())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_yaz(s: *const c_char) {
    let s = unsafe { metin(s) };
    if let Some(i) = IZ.get() { i.yaz(&s) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_metin(s: *const c_char) {
    let s = unsafe { metin(s) };
    if let Some(i) = IZ.get() { i.metin(&s) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cemo_yapistir(s: *const c_char) {
    let s = unsafe { metin(s) };
    if let Some(i) = IZ.get() { i.yapistir(&s) }
}

#[unsafe(no_mangle)]
pub extern "C" fn cemo_pano() -> *mut c_char {
    ver(IZ.get().map(|i| i.pano_al()).unwrap_or_default().replace('\0', ""))
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn cemo_dokun(yuzey: bool, tur: i32, no: i32, x: f32, y: f32, sx: f32, sy: f32, en: f32, boy: f32, yakin: bool, t: i64) -> i64 {
    kopru::dokun(yuzey, tur, no, x, y, sx, sy, en, boy, yakin, t)
}

#[unsafe(no_mangle)]
pub extern "C" fn cemo_emir(n: i32, deger: i32) {
    kopru::emir(n, deger);
}
