//! A line to a pretend service that a test can cut, as if the internet were down.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

/// What's the same for each line, whatever it carries.
#[derive(Default)]
pub(crate) struct Switch {
    is_cut: AtomicBool,
    cut: Notify,
    /// How many connections were made.
    calls: AtomicUsize,
}

impl Switch {
    /// Cuts the line, also for those who are talking, or mends it.
    pub fn cut(&self, is_cut: bool) {
        self.is_cut.store(is_cut, Ordering::SeqCst);
        if is_cut {
            self.cut.notify_waiters();
        }
    }

    /// How many connections have been made since the last time that somebody asked.
    pub fn calls(&self) -> usize {
        self.calls.swap(0, Ordering::SeqCst)
    }

    /// Lets each caller through, until the line is cut.
    pub fn serve<F: Future<Output = ()> + Send + 'static>(
        self: Arc<Self>,
        listener: TcpListener,
        carry: impl Fn(TcpStream) -> F + Send + 'static,
    ) {
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                if self.is_cut.load(Ordering::SeqCst) {
                    continue;
                }
                self.calls.fetch_add(1, Ordering::SeqCst);
                let (line, call) = (self.clone(), carry(client));
                tokio::spawn(async move {
                    tokio::select! {
                        () = call => {}
                        () = line.cut.notified() => {}
                    }
                });
            }
        });
    }
}

/// The line between Friday and a model of the internet.
pub struct Line {
    pub port: u16,
    switch: Arc<Switch>,
}

impl Line {
    /// A line to this port on this computer.
    pub async fn to(port: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (own, switch) = (listener.local_addr().unwrap().port(), Arc::<Switch>::default());
        switch.clone().serve(listener, move |mut client| async move {
            let Ok(mut server) = TcpStream::connect(("127.0.0.1", port)).await else {
                return;
            };
            let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
        });
        Self { port: own, switch }
    }

    pub fn cut(&self, is_cut: bool) {
        self.switch.cut(is_cut);
    }
}
