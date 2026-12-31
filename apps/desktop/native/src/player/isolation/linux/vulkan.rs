//! libmpv advanced control dispatches some synchronous requests (notably
//! screenshots) via the render callback, even while paused or minimized.
//! Keep consuming them without waiting for a paint or for the control pipe.
use super::{
    Draw, Negotiated, Receiver, Result, Signal, UnixStream, Vulkan, ensure, surface_pixels,
};
use openplayer_renderer::vulkan::Destination;
use std::{os::fd::AsFd, sync::mpsc::SyncSender};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(super) fn serve(
    socket: UnixStream,
    mut gpu: Vulkan,
    mut updates: Receiver<()>,
    signal: Signal,
    ready: SyncSender<Option<Negotiated>>,
) -> Result<()> {
    socket.set_nonblocking(true)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()?
        .block_on(async {
            let mut socket = tokio::net::UnixStream::from_std(socket)?;
            ready.send(Some(Negotiated {
                id: gpu.device_id(),
                dma_buf: gpu.can_import_dma_buf(),
            }))?;
            let mut output = None;
            let mut packet = [0; Draw::LEN];
            let mut filled = 0;
            loop {
                // read() is cancellation-safe. Retain partial packets across mpv
                // updates. The host sends exactly one request per acknowledgement.
                let count = tokio::select! {
                    event = updates.recv() => {
                        if event.is_none() { break; }
                        if gpu.update() { signal.wake(); }
                        continue;
                    }
                    count = socket.read(&mut packet[filled..]) => count?,
                };
                if count == 0 {
                    ensure!(filled == 0, "truncated render packet");
                    break;
                }
                filled += count;
                if filled < packet.len() {
                    continue;
                }
                filled = 0;
                let Draw {
                    width,
                    height,
                    surface,
                    slot,
                } = Draw::decode(packet)?;
                let reply = if let Some(slot) = slot {
                    let grant = surface.map(openplayer_isolation::receive_fd).transpose()?;
                    let dma = Destination::DmaBuf {
                        slot,
                        new_fd: grant.as_ref().map(AsFd::as_fd),
                    };
                    match gpu.draw(width, height, dma) {
                        Ok(frame) => u8::from(frame),
                        // A failed import is recoverable even with paused video.
                        Err(_) => 3,
                    }
                } else {
                    let pixels = surface_pixels(&mut output, surface)?;
                    u8::from(gpu.draw(width, height, Destination::Pixels(pixels))?)
                };
                socket.write_all(&[reply]).await?;
            }
            Ok(())
        })
}
