//! Kotlin'deki `Cekirdek` nesnesinin karsiligi.
use crate::izle::{Izleyici, yeni_anahtar};
use jni::{JNIEnv, objects::{JByteArray, JByteBuffer, JObject, JString}, sys::{jboolean, jbyteArray, jint, jlong, jstring}};
use std::{ffi::c_void, sync::{Once, OnceLock}, time::Duration};

static IZ: OnceLock<Izleyici> = OnceLock::new();

fn metin(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

fn java(env: &JNIEnv, s: &str) -> jstring {
    env.new_string(s).map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_hazirla(env: JNIEnv, _o: JObject, ctx: JObject) {
    static BIR: Once = Once::new();
    BIR.call_once(|| {
        if let (Ok(vm), Ok(c)) = (env.get_java_vm(), env.new_global_ref(ctx)) {
            // Baglam uygulama bitene kadar gecerli kalmali.
            unsafe { iroh::dns::install_android_jni_context(vm.get_java_vm_pointer() as *mut c_void, c.as_obj().as_raw() as *mut c_void) };
            std::mem::forget(c);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_yeniAnahtar(env: JNIEnv, _o: JObject) -> jbyteArray {
    env.byte_array_from_slice(&yeni_anahtar()).map_or(std::ptr::null_mut(), |a| a.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_kur(mut env: JNIEnv, _o: JObject, anahtar: JByteArray, takma: JString, cihaz: JString) -> jboolean {
    let (t, c) = (metin(&mut env, &takma), metin(&mut env, &cihaz));
    if let Some(i) = IZ.get() {
        i.ad_degis(&t, &c);
        return 1;
    }
    let Some(k) = env.convert_byte_array(&anahtar).ok().and_then(|v| <[u8; 32]>::try_from(v).ok()) else { return 0 };
    match Izleyici::new(k, &t, &c) {
        Ok(i) => { let _ = IZ.set(i); 1 }
        Err(_) => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_baglan(mut env: JNIEnv, _o: JObject, hedef: JString, sifre: JString) -> jboolean {
    let (h, s) = (metin(&mut env, &hedef), metin(&mut env, &sifre));
    IZ.get().is_some_and(|i| i.baglan(&h, &s)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_durum(env: JNIEnv, _o: JObject, surum: jlong, ms: jint) -> jstring {
    let s = IZ.get().map(|i| i.durum(surum as u64, Duration::from_millis(ms.clamp(0, 5000) as u64))).unwrap_or_default();
    java(&env, &s)
}

/// Kareyi dogrudan cozucunun tamponuna yazar. Donen: sira << 24 | uzunluk; -1 kare yok; -2 tampona sigmadi.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_kare(env: JNIEnv, _o: JObject, tampon: JByteBuffer, ms: jint) -> jlong {
    let (Some(i), Ok(p), Ok(n)) = (IZ.get(), env.get_direct_buffer_address(&tampon), env.get_direct_buffer_capacity(&tampon)) else { return -1 };
    if p.is_null() {
        return -1;
    }
    i.kare(Duration::from_millis(ms.clamp(0, 1000) as u64), |seq, d| {
        if d.len() > n || d.len() >= 1 << 24 {
            return -2;
        }
        // Tampon en az n bayt ve bu cagri boyunca yalnizca bizim.
        unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len()) };
        (seq as i64) << 24 | d.len() as i64
    }).unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_cozuldu(_e: JNIEnv, _o: JObject, seq: jlong) -> jboolean {
    IZ.get().is_some_and(|i| i.cozuldu(seq as u32)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_imlec(_e: JNIEnv, _o: JObject) -> jlong {
    IZ.get().map_or(-1, |i| i.imlec())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_olcum(env: JNIEnv, _o: JObject) -> jstring {
    java(&env, &IZ.get().and_then(|i| serde_json::to_string(&i.olcum()).ok()).unwrap_or_else(|| "{}".into()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_yaz(mut env: JNIEnv, _o: JObject, s: JString) {
    let s = metin(&mut env, &s);
    if let Some(i) = IZ.get() { i.yaz(&s) }
}

/// 0 bitir, 1 yeni cozucu, 2 duraklat, 3 surdur, 4 ekran sec, 5 kalite, 6 ag degisti.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_emir(_e: JNIEnv, _o: JObject, n: jint, deger: jint) {
    let Some(i) = IZ.get() else { return };
    match n {
        0 => i.bitir(),
        1 => i.yeni_cozucu(),
        2 => i.duraklat(true),
        3 => i.duraklat(false),
        4 => i.ekran_sec(deger.clamp(0, 7) as u8),
        5 => i.kalite(deger.clamp(0, 4) as u8),
        6 => i.ag_degisti(),
        _ => {}
    }
}
