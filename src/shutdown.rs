//! A shutdown signal shared by the server and long-lived streams.

use tokio::sync::watch;

#[derive(Clone)]
pub struct Shutdown(watch::Sender<bool>, watch::Receiver<bool>);

impl Default for Shutdown {
    fn default() -> Self {
        let (tx, rx) = watch::channel(false);
        Shutdown(tx, rx)
    }
}

impl Shutdown {
    pub fn trigger(&self) {
        let _ = self.0.send(true);
    }

    pub fn is_triggered(&self) -> bool {
        *self.1.borrow()
    }

    pub async fn wait(&self) {
        let mut rx = self.1.clone();
        let _ = rx.wait_for(|v| *v).await;
    }
}
