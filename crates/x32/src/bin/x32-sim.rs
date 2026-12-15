//! Standalone X32 simulator binary. Prints the port it listens on.
//!
//! Usage: `x32-sim [port]` (default 10023). This is a *simulated* console for offline
//! development and demos; point MixMaster AI at it only in demo mode.

use std::time::Duration;

#[tokio::main]
async fn main() {
    let port: u16 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(10023);
    match x32::sim::spawn(port).await {
        Ok(h) => {
            println!("SIMULATED X32 console listening on 0.0.0.0:{} (X32-SIM, not real hardware)", h.port);
            loop {
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        }
        Err(e) => {
            eprintln!("failed to start simulator on port {port}: {e}");
            std::process::exit(1);
        }
    }
}
