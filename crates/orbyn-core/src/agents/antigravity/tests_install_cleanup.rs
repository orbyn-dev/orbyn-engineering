use super::runtime::AntigravityCliReleaseAsset;
use super::runtime_install::{install_asset, take_scoped_dir_drops};
use crate::testing::TempDir;

#[tokio::test(flavor = "current_thread")]
async fn install_failure_removes_staging_off_the_tokio_worker() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let worker_tid = std::thread::current().id();
    let dir = TempDir::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut req = [0u8; 1024];
            let _ = stream.read(&mut req).await;
            let _ = stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial",
                )
                .await;
            let _ = stream.shutdown().await;
        }
    });
    let asset = AntigravityCliReleaseAsset {
        version: "1.9.0".into(),
        url: format!("http://{addr}/truncated.tar.gz"),
        sha512: "0".repeat(128),
        format: super::runtime::AssetFormat::TarGz,
        executable_name: super::runtime::cli_executable_name().to_owned(),
    };
    let http = reqwest::Client::new();
    let _ = take_scoped_dir_drops();
    let error = match install_asset(dir.path(), &http, &asset).await {
        Err(error) => error,
        Ok(_) => panic!("a truncated download must fail the install"),
    };
    assert!(matches!(
        error,
        crate::error::CoreError::EngineUnavailable(_)
    ));
    server.abort();

    let dropped: Vec<_> = take_scoped_dir_drops()
        .into_iter()
        .filter(|(path, _)| path.starts_with(dir.path()))
        .collect();
    assert!(
        !dropped.is_empty(),
        "the failed install must drop its staging folder"
    );
    for (path, thread) in dropped {
        assert_ne!(
            thread,
            worker_tid,
            "cleanup of staging folder {} must run off the Tokio worker thread",
            path.display()
        );
    }
    let leftovers: Vec<_> =
        std::fs::read_dir(super::runtime::managed_root_dir(dir.path()).join("versions"))
            .expect("the versions folder exists")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".install-"))
            .collect();
    assert!(
        leftovers.is_empty(),
        "the failed install left its staging folder behind"
    );
}
