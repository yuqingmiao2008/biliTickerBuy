use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let bind = std::env::var("BTB_BIND").unwrap_or_else(|_| "127.0.0.1:7860".to_string());
    let data_dir = std::env::var("BTB_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));

    match btb_core::server::start_local_server(data_dir, &bind).await {
        Ok(mut handle) => {
            println!("BTB Rust Core listening on http://{}", handle.addr);
            let _ = tokio::signal::ctrl_c().await;
            handle.stop();
        }
        Err(e) => {
            eprintln!("Failed to start server: {e}");
            std::process::exit(1);
        }
    }
}
