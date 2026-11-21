//! Application context for the Android crates that need it. The Dioxus shell gets
//! it from tao; the Flutter host passes it in from its Activity.

use jni::{
    objects::{JClass, JObject},
    EnvUnowned,
};
use std::sync::OnceLock;

static INITIALIZED: OnceLock<()> = OnceLock::new();

/// Called once from the Activity with its application context. Later calls do nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_bot_kanto_flutter_KantoNative_initialize<'local>(
    mut unowned: EnvUnowned<'local>,
    _class: JClass<'local>,
    context: JObject<'local>,
) {
    let _ = unowned.with_env(|env| -> jni::errors::Result<()> {
        if INITIALIZED.get().is_some() {
            return Ok(());
        }
        let vm = env.get_java_vm()?;
        let global = env.new_global_ref(&context)?;
        // SAFETY: the VM and this global reference stay valid for the whole process,
        // and the reference is intentionally never released.
        unsafe {
            ndk_context::initialize_android_context(vm.get_raw().cast(), global.as_raw().cast());
        }
        std::mem::forget(global);
        rustls_platform_verifier::android::init_with_env(env, context)?;
        let _ = INITIALIZED.set(());
        Ok(())
    });
}
