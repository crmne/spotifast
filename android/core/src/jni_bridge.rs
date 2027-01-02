//! JNI entry points for `rocks.spotifast.tv.core.Native`, and its audio,
//! storage and event callbacks as the core's [`Host`].

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use jni::objects::{GlobalRef, JByteArray, JClass, JFloatArray, JObject, JString, JValue};
use jni::sys::{jboolean, jlong};
use jni::{JNIEnv, JavaVM};

use crate::backend::{self, Backend};
use crate::host::Host;

struct Bridge {
    vm: JavaVM,
    class: GlobalRef,
}

impl Bridge {
    /// Runs `call` attached to the VM, clearing any Java exception so it
    /// never surfaces in the next, unrelated call from the same thread.
    fn with<T>(
        &self,
        call: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>,
    ) -> Option<T> {
        let mut env = self.vm.attach_current_thread_permanently().ok()?;
        let result = env.with_local_frame(8, |env| {
            let class: &JClass = self.class.as_obj().into();
            call(env, class)
        });
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_describe();
                    let _ = env.exception_clear();
                }
                log::error!("JNI: {error}");
                None
            }
        }
    }

    fn void(&self, name: &str) {
        self.with(|env, class| env.call_static_method(class, name, "()V", &[]).map(drop));
    }
}

impl Host for Bridge {
    fn reply(&self, id: i64, ok: bool, body: &str) {
        self.with(|env, class| {
            let body = env.new_string(body)?;
            env.call_static_method(
                class,
                "onReply",
                "(JZLjava/lang/String;)V",
                &[id.into(), ok.into(), JValue::Object(&body)],
            )
            .map(drop)
        });
    }

    fn event(&self, json: &str) {
        self.with(|env, class| {
            let json = env.new_string(json)?;
            env.call_static_method(
                class,
                "onEvent",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&json)],
            )
            .map(drop)
        });
    }

    fn secret_save(&self, name: &str, value: &[u8]) -> bool {
        self.with(|env, class| {
            let name = env.new_string(name)?;
            let value = env.byte_array_from_slice(value)?;
            env.call_static_method(
                class,
                "secretSave",
                "(Ljava/lang/String;[B)Z",
                &[JValue::Object(&name), JValue::Object(&value)],
            )?
            .z()
        })
        .unwrap_or(false)
    }

    fn secret_load(&self, name: &str) -> Option<Vec<u8>> {
        self.with(|env, class| {
            let name = env.new_string(name)?;
            let value = env
                .call_static_method(
                    class,
                    "secretLoad",
                    "(Ljava/lang/String;)[B",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            if value.is_null() {
                return Ok(None);
            }
            env.convert_byte_array(JByteArray::from(value)).map(Some)
        })
        .flatten()
    }

    fn secret_delete(&self, name: &str) {
        self.with(|env, class| {
            let name = env.new_string(name)?;
            env.call_static_method(
                class,
                "secretDelete",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&name)],
            )
            .map(drop)
        });
    }

    fn audio_write(&self, samples: &[i16]) -> bool {
        self.with(|env, class| {
            let array = env.new_short_array(samples.len() as i32)?;
            env.set_short_array_region(&array, 0, samples)?;
            env.call_static_method(class, "audioWrite", "([S)Z", &[JValue::Object(&array)])?
                .z()
        })
        .unwrap_or(false)
    }

    fn audio_play(&self) {
        self.void("audioPlay");
    }

    fn audio_pause(&self) {
        self.void("audioPause");
    }

    fn audio_flush(&self) {
        self.void("audioFlush");
    }
}

fn text(env: &mut JNIEnv, value: &JString) -> String {
    env.get_string(value).map(Into::into).unwrap_or_default()
}

#[unsafe(no_mangle)]
extern "system" fn Java_rocks_spotifast_tv_core_Native_start(
    mut env: JNIEnv,
    class: JClass,
    files: JString,
    cache: JString,
    config: JString,
) -> jboolean {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("spotifast")
            .with_max_level(log::LevelFilter::Info),
    );
    std::panic::set_hook(Box::new(|info| log::error!("panic: {info}")));
    let files = PathBuf::from(text(&mut env, &files));
    let cache = PathBuf::from(text(&mut env, &cache));
    let config = text(&mut env, &config);
    let (Ok(vm), Ok(class)) = (env.get_java_vm(), env.new_global_ref(class)) else {
        return false.into();
    };
    crate::host::install(Arc::new(Bridge { vm, class }));
    catch_unwind(|| match Backend::start(files, cache, &config) {
        Ok(()) => true,
        Err(error) => {
            log::error!("core did not start: {error:#}");
            false
        }
    })
    .unwrap_or(false)
    .into()
}

#[unsafe(no_mangle)]
extern "system" fn Java_rocks_spotifast_tv_core_Native_request(
    mut env: JNIEnv,
    _: JClass,
    id: jlong,
    method: JString,
    args: JString,
) {
    let method = text(&mut env, &method);
    let args = text(&mut env, &args);
    let _ = catch_unwind(AssertUnwindSafe(|| backend::request(id, method, &args)));
}

/// Fills `bars` with the sound's spectrum now, 0 to 1. False once at rest.
#[unsafe(no_mangle)]
extern "system" fn Java_rocks_spotifast_tv_core_Native_spectrum(
    env: JNIEnv,
    _: JClass,
    bars: JFloatArray,
) -> jboolean {
    let Some(levels) = catch_unwind(backend::spectrum).ok().flatten() else {
        return false.into();
    };
    let count = env.get_array_length(&bars).unwrap_or(0).max(0) as usize;
    let levels = &levels[..count.min(levels.len())];
    env.set_float_array_region(&bars, 0, levels).is_ok().into()
}
