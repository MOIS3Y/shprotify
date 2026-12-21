//! Own HTTP/1 connections so shutdown can interrupt a blocked socket write.
//!
//! Stopping the audio producer alone cannot wake a connection waiting for
//! a slow player to read. Drop that connection and give other requests a
//! bounded drain period before the application closes background services.

use std::{future::Future, time::Duration};

use axum::{Router, serve::Listener};
use hyper::{
    server::conn::http1,
    service::{Service, service_fn},
};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
};

use crate::api::PlaybackStream;

/// Leave time for workers and SQLite to close within the Compose grace period.
pub(super) const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// Stop accepting before notifying clients. Join every connection task,
/// including cancelled ones, before releasing the router's services.
pub(super) async fn serve(
    mut listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()>,
    grace: Duration,
) {
    let (stop, stopping) = watch::channel(());
    let mut connections = JoinSet::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            biased;
            () = &mut shutdown => break,
            Some(result) = connections.join_next() => {
                report(result);
            }
            (socket, _) = Listener::accept(&mut listener) => {
                connections.spawn(connection(
                    socket, router.clone(), stopping.clone(),
                ));
            }
        }
    }
    drop(listener);
    drop(stop);
    let drain = async {
        while let Some(result) = connections.join_next().await {
            report(result);
        }
    };
    if tokio::time::timeout(grace, drain).await.is_err() {
        tracing::warn!(remaining = connections.len(), "HTTP drain timed out");
        connections.shutdown().await;
    }
}

/// Normal disconnects are handled in the connection task. Surface panics.
fn report(result: Result<(), tokio::task::JoinError>) {
    if let Err(error) = result {
        tracing::warn!(%error, "HTTP connection task failed");
    }
}

/// HTTP/1 serves one response at a time. Reset the playback flag on each
/// request so a later write on the same keep-alive socket can finish.
async fn connection(
    socket: TcpStream,
    router: Router,
    mut stopping: watch::Receiver<()>,
) {
    let router = TowerToHyperService::new(router);
    let (playing, mut playback) = watch::channel(false);
    let service = service_fn(|request| {
        playing.send_replace(false);
        let response = router.call(request);
        async {
            let response = response.await?;
            if response.extensions().get::<PlaybackStream>().is_some() {
                playing.send_replace(true);
            }
            Ok::<_, std::convert::Infallible>(response)
        }
    });
    let http =
        http1::Builder::new().serve_connection(TokioIo::new(socket), service);
    tokio::pin!(http);
    let result = tokio::select! {
        result = &mut http => result,
        _ = stopping.changed() => {
            http.as_mut().graceful_shutdown();
            // The handler may still be opening the file when shutdown starts.
            tokio::select! {
                _ = playback.wait_for(|active| *active) => return,
                result = &mut http => result,
            }
        }
    };
    if let Err(error) = result {
        tracing::trace!(%error, "HTTP connection closed");
    }
}

#[cfg(test)]
mod tests {
    //! Exercise shutdown over TCP, including HTTP/1 connection reuse.

    use super::*;
    use axum::{Extension, body::Body, routing::get};
    use std::sync::Arc;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        sync::Notify,
        time::timeout,
    };

    /// A player that stops reading must not delay shutdown. A later API
    /// request on a former playback socket must still finish.
    #[tokio::test]
    async fn interrupts_playback_but_drains_reused_connections() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let stop = Arc::new(Notify::new());
        let router = Router::new()
            .route(
                "/short",
                get(|| async { (Extension(PlaybackStream), "x") }),
            )
            .route(
                "/play",
                get(|| async {
                    let body =
                        Body::from_stream(futures_util::stream::pending::<
                            Result<String, std::io::Error>,
                        >());
                    (Extension(PlaybackStream), body)
                }),
            )
            .route(
                "/write",
                get({
                    let started = started.clone();
                    let release = release.clone();
                    move || async move {
                        started.notify_one();
                        release.notified().await;
                        "saved"
                    }
                }),
            );
        let server = tokio::spawn(serve(
            listener,
            router,
            stop.clone().notified_owned(),
            DRAIN_TIMEOUT,
        ));
        timeout(Duration::from_secs(3), async {
            let mut player = TcpStream::connect(addr).await.unwrap();
            send(&mut player, "play").await;
            headers(&mut player).await;
            let mut api = TcpStream::connect(addr).await.unwrap();
            send(&mut api, "short").await;
            headers(&mut api).await;
            assert_eq!(api.read_u8().await.unwrap(), b'x');
            send(&mut api, "write").await;
            started.notified().await;
            stop.notify_one();
            assert_eq!(player.read(&mut [0]).await.unwrap(), 0);
            assert!(TcpStream::connect(addr).await.is_err());
            release.notify_one();
            let mut result = String::new();
            api.read_to_string(&mut result).await.unwrap();
            assert!(result.ends_with("saved"));
            server.await.unwrap();
        })
        .await
        .unwrap();
    }

    /// The deadline also covers clients that never finish uploading.
    #[tokio::test]
    async fn bounds_the_wait_for_a_stalled_request() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let signal = stop.clone();
        let router = Router::new().route(
            "/",
            get(move || async move {
                signal.notify_one();
                std::future::pending::<String>().await
            }),
        );
        let server = tokio::spawn(serve(
            listener,
            router,
            stop.notified_owned(),
            Duration::from_millis(50),
        ));
        let mut client = TcpStream::connect(addr).await.unwrap();
        send(&mut client, "").await;
        timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(client.read(&mut [0]).await.unwrap(), 0);
    }

    /// Send a keep-alive request without a client library buffering the body.
    async fn send(socket: &mut TcpStream, path: &str) {
        let request =
            format!("GET /{path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        socket.write_all(request.as_bytes()).await.unwrap();
    }

    /// Leave every response body byte in the socket for the caller.
    async fn headers(socket: &mut TcpStream) {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(socket.read_u8().await.unwrap());
        }
        assert!(head.starts_with(b"HTTP/1.1 200"));
    }
}
