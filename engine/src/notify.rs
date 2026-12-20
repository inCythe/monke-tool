//! Device notifications.
//!
//! On Android this posts a real system notification through
//! `NotificationManager` (via JNI), so a drop or a rejoin is visible while the
//! app is in the background. Elsewhere it is a no-op.

/// Initialise the notification bridge (Android only).
#[cfg(target_os = "android")]
pub fn init(app: &winit::platform::android::activity::AndroidApp) {
    imp::init(app);
}

/// Hold a partial wake lock while monitoring so Android does not suspend the
/// engine thread when the app is in the background or the screen goes off.
pub fn hold_wake_lock(on: bool) {
    #[cfg(target_os = "android")]
    imp::hold_wake_lock(on);

    #[cfg(not(target_os = "android"))]
    {
        let _ = on;
    }
}

/// Post a notification. Never panics; failures are swallowed.
pub fn notify(title: &str, body: &str) {
    #[cfg(target_os = "android")]
    imp::post(title, body, 1, false);

    #[cfg(not(target_os = "android"))]
    {
        let _ = (title, body);
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::OnceLock;

    use jni::objects::{JObject, JValue};
    use jni::sys::{jobject, JavaVM as RawVm};
    use jni::{JNIEnv, JavaVM};

    struct Bridge {
        vm: JavaVM,
        activity: jobject,
    }

    // Both handles come from winit and stay valid for the app's lifetime.
    unsafe impl Send for Bridge {}
    unsafe impl Sync for Bridge {}

    static BRIDGE: OnceLock<Bridge> = OnceLock::new();

    const CHANNEL_ID: &str = "monke";
    const CHANNEL_NAME: &str = "Monke Tool";

    pub fn init(app: &winit::platform::android::activity::AndroidApp) {
        let raw = app.vm_as_ptr() as *mut RawVm;
        let Ok(vm) = (unsafe { JavaVM::from_raw(raw) }) else {
            return;
        };
        let _ = BRIDGE.set(Bridge {
            vm,
            activity: app.activity_as_ptr() as jobject,
        });
    }

    fn context(env: &mut JNIEnv, bridge: &Bridge) -> Option<JObject<'static>> {
        let activity = unsafe { JObject::from_raw(bridge.activity) };
        // The app context outlives every call here; the reference is promoted so
        // it can be returned out of the borrow (JNI refs are process-global).
        let ctx = env
            .call_method(activity, "getApplicationContext", "()Landroid/content/Context;", &[])
            .ok()?
            .l()
            .ok()?;
        Some(unsafe { JObject::from_raw(ctx.into_raw()) })
    }

    fn manager(env: &mut JNIEnv, ctx: &JObject) -> Option<JObject<'static>> {
        let name = env.new_string("notification").ok()?;
        let m = env
            .call_method(
                ctx,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&JObject::from(name))],
            )
            .ok()?
            .l()
            .ok()?;
        Some(unsafe { JObject::from_raw(m.into_raw()) })
    }

    fn ensure_channel(env: &mut JNIEnv, ctx: &JObject, mgr: &JObject) {
        let Ok(class) = env.find_class("android/app/NotificationChannel") else {
            return;
        };
        let (Ok(id), Ok(name)) = (
            env.new_string(CHANNEL_ID),
            env.new_string(CHANNEL_NAME),
        ) else {
            return;
        };
        let Ok(channel) = env.new_object(
            class,
            "(Ljava/lang/String;Ljava/lang/CharSequence;I)V",
            &[
                JValue::Object(&JObject::from(id)),
                JValue::Object(&JObject::from(name)),
                JValue::Int(3), // IMPORTANCE_DEFAULT
            ],
        ) else {
            return;
        };
        let _ = env.call_method(
            mgr,
            "createNotificationChannel",
            "(Landroid/app/NotificationChannel;)V",
            &[JValue::Object(&channel)],
        );
        let _ = ctx;
    }

    fn small_icon(env: &mut JNIEnv, ctx: &JObject) -> i32 {
        let resources = env
            .call_method(ctx, "getResources", "()Landroid/content/res/Resources;", &[])
            .and_then(|v| v.l());
        let package = env
            .call_method(ctx, "getPackageName", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l());
        let (Ok(resources), Ok(package)) = (resources, package) else {
            return 0;
        };
        let (Ok(name), Ok(kind)) = (env.new_string("ic_launcher"), env.new_string("mipmap")) else {
            return 0;
        };
        env.call_method(
            resources,
            "getIdentifier",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
            &[
                JValue::Object(&JObject::from(name)),
                JValue::Object(&JObject::from(kind)),
                JValue::Object(&package),
            ],
        )
        .and_then(|v| v.i())
        .unwrap_or(0)
    }

    static WAKE_LOCK: std::sync::Mutex<Option<jni::objects::GlobalRef>> =
        std::sync::Mutex::new(None);

    /// `PowerManager.PARTIAL_WAKE_LOCK` keeps the CPU alive without the screen.
    /// Without it a backgrounded app can be frozen and the rejoin loop stalls.
    pub fn hold_wake_lock(on: bool) {
        let Some(bridge) = BRIDGE.get() else {
            return;
        };
        let Ok(mut env) = bridge.vm.attach_current_thread() else {
            return;
        };

        if on {
            let mut slot = WAKE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_some() {
                return; // already held
            }
            let res = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
                let Some(ctx) = context(env, bridge) else {
                    return Ok(());
                };
                let name = env.new_string("power")?;
                let pm = env.call_method(
                    &ctx,
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(&JObject::from(name))],
                )?.l()?;
                let tag = env.new_string("monke:engine")?;
                // 1 == PowerManager.PARTIAL_WAKE_LOCK
                let lock = env.call_method(
                    &pm,
                    "newWakeLock",
                    "(ILjava/lang/String;)Landroid/os/PowerManager$WakeLock;",
                    &[JValue::Int(1), JValue::Object(&JObject::from(tag))],
                )?.l()?;
                env.call_method(&lock, "setReferenceCounted", "(Z)V", &[JValue::Bool(0)])?;
                // Acquire with a long timeout so a crash cannot pin the CPU on.
                env.call_method(&lock, "acquire", "(J)V", &[JValue::Long(6 * 60 * 60 * 1000)])?;
                let global = env.new_global_ref(&lock)?;
                *slot = Some(global);
                Ok(())
            });
            match res {
                Ok(()) if slot.is_some() => log::info!("wake lock acquired"),
                Ok(()) => log::warn!("wake lock: no android context"),
                Err(e) => log::warn!("wake lock failed: {e:?}"),
            }
        } else {
            let mut slot = WAKE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(global) = slot.take() {
                let _ = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
                    env.call_method(&global, "release", "()V", &[])?;
                    Ok(())
                });
            }
        }
    }

    pub fn cancel(id: i32) {
        let Some(bridge) = BRIDGE.get() else {
            return;
        };
        let Ok(mut env) = bridge.vm.attach_current_thread() else {
            return;
        };
        let _ = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
            let Some(ctx) = context(env, bridge) else {
                return Ok(());
            };
            let Some(mgr) = manager(env, &ctx) else {
                return Ok(());
            };
            let tag = env.new_string("monke")?;
            env.call_method(
                &mgr,
                "cancel",
                "(Ljava/lang/String;I)V",
                &[JValue::Object(&JObject::from(tag)), JValue::Int(id)],
            )?;
            Ok(())
        });
    }

    pub fn post(title: &str, body: &str, id: i32, ongoing: bool) {
        let Some(bridge) = BRIDGE.get() else {
            return;
        };
        let Ok(mut env) = bridge.vm.attach_current_thread() else {
            return;
        };
        let _ = env.with_local_frame(24, |env| -> jni::errors::Result<()> {
            let Some(ctx) = context(env, bridge) else {
                return Ok(());
            };
            let Some(mgr) = manager(env, &ctx) else {
                return Ok(());
            };
            ensure_channel(env, &ctx, &mgr);

            let builder_class = env.find_class("android/app/Notification$Builder")?;
            let channel = env.new_string(CHANNEL_ID)?;
            let builder = env.new_object(
                builder_class,
                "(Landroid/content/Context;Ljava/lang/String;)V",
                &[JValue::Object(&ctx), JValue::Object(&JObject::from(channel))],
            )?;

            let ret = "(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;";
            let t = env.new_string(title)?;
            env.call_method(&builder, "setContentTitle", ret, &[JValue::Object(&JObject::from(t))])?;
            let b = env.new_string(body)?;
            env.call_method(&builder, "setContentText", ret, &[JValue::Object(&JObject::from(b))])?;
            let icon = small_icon(env, &ctx);
            env.call_method(
                &builder,
                "setSmallIcon",
                "(I)Landroid/app/Notification$Builder;",
                &[JValue::Int(if icon > 0 { icon } else { 0x0108_0000 })],
            )?;
            env.call_method(
                &builder,
                "setAutoCancel",
                "(Z)Landroid/app/Notification$Builder;",
                &[JValue::Bool(if ongoing { 0 } else { 1 })],
            )?;
            env.call_method(
                &builder,
                "setOngoing",
                "(Z)Landroid/app/Notification$Builder;",
                &[JValue::Bool(if ongoing { 1 } else { 0 })],
            )?;
            env.call_method(
                &builder,
                "setOnlyAlertOnce",
                "(Z)Landroid/app/Notification$Builder;",
                &[JValue::Bool(1)],
            )?;

            let notification = env
                .call_method(&builder, "build", "()Landroid/app/Notification;", &[])?
                .l()?;
            let tag = env.new_string("monke")?;
            env.call_method(
                &mgr,
                "notify",
                "(Ljava/lang/String;ILandroid/app/Notification;)V",
                &[
                    JValue::Object(&JObject::from(tag)),
                    JValue::Int(id),
                    JValue::Object(&notification),
                ],
            )?;
            Ok(())
        });
    }
}
