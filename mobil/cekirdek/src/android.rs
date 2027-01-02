//! Kotlin'deki `Cekirdek` nesnesinin karsiligi.
use crate::{izle::yeni_anahtar, kopru::{self, IZ}};
use jni::{JNIEnv, objects::{JByteArray, JByteBuffer, JObject, JString}, sys::{jboolean, jbyteArray, jfloat, jint, jlong, jstring}};
use std::{ffi::c_void, sync::Once, time::Duration};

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
    kopru::kur(&env.convert_byte_array(&anahtar).unwrap_or_default(), &t, &c) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_baglan(mut env: JNIEnv, _o: JObject, hedef: JString, sifre: JString, nesil: jint) -> jboolean {
    let (h, s) = (metin(&mut env, &hedef), metin(&mut env, &sifre));
    IZ.get().is_some_and(|i| i.baglan(&h, &s, nesil as u32)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_durum(env: JNIEnv, _o: JObject, surum: jlong, ms: jint) -> jstring {
    let s = IZ.get().map(|i| i.durum(surum as u64, Duration::from_millis(ms.clamp(0, 5000) as u64))).unwrap_or_default();
    java(&env, &s)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_kare(env: JNIEnv, _o: JObject, tampon: JByteBuffer, ms: jint) -> jlong {
    let (Ok(p), Ok(n)) = (env.get_direct_buffer_address(&tampon), env.get_direct_buffer_capacity(&tampon)) else { return -1 };
    unsafe { kopru::kare(p, n, ms) }
}

/// Tampon yerel bayt sirasinda ve 16 bit hizali olmali.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_ses(env: JNIEnv, _o: JObject, tampon: JByteBuffer) -> jboolean {
    let (Ok(p), Ok(n)) = (env.get_direct_buffer_address(&tampon), env.get_direct_buffer_capacity(&tampon)) else { return 0 };
    (p.align_offset(2) == 0 && unsafe { kopru::ses(p as *mut i16, n / 4) }) as jboolean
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

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_metin(mut env: JNIEnv, _o: JObject, s: JString) {
    let s = metin(&mut env, &s);
    if let Some(i) = IZ.get() { i.metin(&s) }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_yapistir(mut env: JNIEnv, _o: JObject, s: JString) {
    let s = metin(&mut env, &s);
    if let Some(i) = IZ.get() { i.yapistir(&s) }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_panoAl(env: JNIEnv, _o: JObject) -> jstring {
    java(&env, &IZ.get().map(|i| i.pano_al()).unwrap_or_default())
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_dokun(_e: JNIEnv, _o: JObject, yuzey: jboolean, tur: jint, no: jint, x: jfloat, y: jfloat, sx: jfloat, sy: jfloat, en: jfloat, boy: jfloat, yakin: jboolean, t: jlong) -> jlong {
    kopru::dokun(yuzey != 0, tur, no, x, y, sx, sy, en, boy, yakin != 0, t)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_cemodesk_mobil_Cekirdek_emir(_e: JNIEnv, _o: JObject, n: jint, deger: jint) {
    kopru::emir(n, deger);
}
