#[cfg(target_os = "android")]
mod android_jni {
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use jni::objects::{JClass, JString};
    use jni::sys::jint;
    use jni::JNIEnv;
    use parking_lot::Mutex;
    use tokio::runtime::Runtime;

    use crate::server::{start_local_server, ServerHandle};

    struct EmbeddedRuntime {
        rt: Runtime,
        server: Option<ServerHandle>,
    }

    static ENGINE: OnceLock<Mutex<EmbeddedRuntime>> = OnceLock::new();

    fn get_engine() -> &'static Mutex<EmbeddedRuntime> {
        ENGINE.get_or_init(|| {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(4)
                .thread_name("btb-rust-worker")
                .build()
                .expect("failed to build tokio runtime");
            Mutex::new(EmbeddedRuntime { rt, server: None })
        })
    }

    #[no_mangle]
    pub extern "system" fn Java_com_btb_rust_BtbNative_startServer<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        data_dir: JString<'local>,
    ) -> jint {
        let dir_str: String = match env.get_string(&data_dir) {
            Ok(s) => s.into(),
            Err(_) => return -1,
        };

        let mut guard = get_engine().lock();
        if let Some(ref handle) = guard.server {
            return handle.port() as jint;
        }

        let res = guard
            .rt
            .block_on(start_local_server(PathBuf::from(dir_str), "127.0.0.1:0"));
        match res {
            Ok(handle) => {
                let port = handle.port() as jint;
                guard.server = Some(handle);
                port
            }
            Err(_) => -2,
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_btb_rust_BtbNative_stopServer<'local>(
        _env: JNIEnv<'local>,
        _class: JClass<'local>,
    ) {
        let mut guard = get_engine().lock();
        if let Some(mut handle) = guard.server.take() {
            handle.stop();
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_btb_rust_BtbNative_getPort<'local>(
        _env: JNIEnv<'local>,
        _class: JClass<'local>,
    ) -> jint {
        let guard = get_engine().lock();
        guard
            .server
            .as_ref()
            .map(|h| h.port() as jint)
            .unwrap_or(0)
    }
}
