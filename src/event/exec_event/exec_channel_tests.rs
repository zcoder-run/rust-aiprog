use super::*;
use crate::event::exec_event::{AipRun, AipRunStatus};
use uuid::Uuid;

type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>; // For tests.

#[tokio::test]
async fn test_event_exec_channel_send_recv() -> Result<()> {
    // -- Setup & Fixtures
    let (tx, mut rx) = new_exec_channel();
    let event = sample_event();

    // -- Exec
    tx.send(event.clone()).await?;
    let received = rx.recv().await;

    // -- Check
    assert_eq!(received, Some(event));
    Ok(())
}

#[tokio::test]
async fn test_event_exec_channel_clone_sender_keeps_stream_open() -> Result<()> {
    // -- Setup & Fixtures
    let (tx, mut rx) = new_exec_channel();
    let tx_clone = tx.clone();
    let first = sample_event();
    let second = sample_event();

    // -- Exec
    tx.send(first.clone()).await?;
    drop(tx);
    tx_clone.send(second.clone()).await?;
    drop(tx_clone);
    let received_first = rx.recv().await;
    let received_second = rx.recv().await;
    let closed = rx.recv().await;

    // -- Check
    assert_eq!(received_first, Some(first));
    assert_eq!(received_second, Some(second));
    assert_eq!(closed, None);
    Ok(())
}

#[tokio::test]
async fn test_event_exec_channel_drains_buffer_before_none() -> Result<()> {
    // -- Setup & Fixtures
    let (tx, mut rx) = new_exec_channel();
    let first = sample_event();
    let second = sample_event();

    // -- Exec
    tx.send(first.clone()).await?;
    tx.send(second.clone()).await?;
    drop(tx);
    let received_first = rx.recv().await;
    let received_second = rx.recv().await;
    let closed = rx.recv().await;

    // -- Check
    assert_eq!(received_first, Some(first));
    assert_eq!(received_second, Some(second));
    assert_eq!(closed, None);
    Ok(())
}

#[tokio::test]
async fn test_event_exec_channel_into_sync_preserves_queue() -> Result<()> {
    // -- Setup & Fixtures
    let (tx, rx) = new_exec_channel();
    let first = sample_event();
    let second = sample_event();
    tx.send(first.clone()).await?;

    // -- Exec
    let rx = rx.into_sync();
    tx.send(second.clone()).await?;
    drop(tx);
    let (received_first, received_second, closed) =
        tokio::task::spawn_blocking(move || (rx.recv(), rx.recv(), rx.recv())).await?;

    // -- Check
    assert_eq!(received_first, Some(first));
    assert_eq!(received_second, Some(second));
    assert_eq!(closed, None);
    Ok(())
}

#[tokio::test]
async fn test_event_exec_channel_send_receiver_disconnected() -> Result<()> {
    // -- Setup & Fixtures
    let (tx, rx) = new_exec_channel();
    drop(rx);

    // -- Exec
    let result = tx.send(sample_event()).await;

    // -- Check
    assert!(matches!(result, Err(AipExecSendError)));
    Ok(())
}

#[tokio::test]
async fn test_event_exec_channel_backpressure_waits_for_capacity() -> Result<()> {
    // -- Setup & Fixtures
    const DEFAULT_CAPACITY: usize = 1000; // Matches the event::base default.
    let (tx, mut rx) = new_exec_channel();
    for _ in 0..DEFAULT_CAPACITY {
        tx.send(sample_event()).await?;
    }
    let mut send = std::pin::pin!(tx.send(sample_event()));

    // -- Exec
    tokio::select! {
        biased;
        result = &mut send => panic!("send completed while the queue was full: {result:?}"),
        () = std::future::ready(()) => {}
    }
    let first = rx.recv().await.ok_or("should receive a queued event")?;
    send.await?;

    // -- Check
    assert!(matches!(first, AipExecEvent::RunCreated(_)));
    Ok(())
}

// -- Test Support

fn sample_event() -> AipExecEvent {
    AipExecEvent::RunCreated(AipRun {
        id: Uuid::now_v7(),
        parent_id: None,
        kind: Some("script".to_string()),
        label: None,
        status: AipRunStatus::Pending,
        start_us: None,
        end_us: None,
        params: None,
        data: None,
        output: None,
        error: None,
    })
}
