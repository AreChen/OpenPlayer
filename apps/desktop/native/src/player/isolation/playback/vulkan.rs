//! The advanced libmpv API services synchronous screenshots on the render
//! thread. Never put its wakeups behind a potentially blocking control call.
//! There is one outstanding draw at most and no queue of video frames.
use super::{
    AdapterLuid, Arc, Context, Mpv, Render, Reply, Result, Signal, Surface, WorkerRenderer, mpsc,
};
use std::{sync::mpsc as sync, thread};

pub(super) struct VulkanThread {
    tx: Option<mpsc::Sender<Render>>,
    rx: sync::Receiver<Result<Reply>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl VulkanThread {
    pub(super) fn start(mpv: Arc<Mpv>, adapter: AdapterLuid, signal: Signal) -> Result<Self> {
        let (tx, mut requests) = mpsc::channel(1);
        let (ready, device_rx) = sync::sync_channel(1);
        let control = mpv.clone();
        let (responses, rx) = sync::sync_channel(1);
        let thread = thread::Builder::new()
            .name("mpv-vulkan".into())
            .spawn(move || {
                let result = (|| -> Result<_> {
                    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
                    let (render, updates, selection) = WorkerRenderer::vulkan(mpv, adapter)?;
                    Ok((runtime, Surface::new(render), updates, selection))
                })();
                let (runtime, mut surface, mut updates, selection) = match result {
                    Ok(ready) => ready,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(selection)).is_err() {
                    return;
                }
                runtime.block_on(async {
                    loop {
                        tokio::select! {
                            update = updates.recv() => {
                                if update.is_none() { break; }
                                if surface.render.context.updated() { signal.wake(); }
                            }
                            request = requests.recv() => {
                                let Some(request) = request else { break; };
                                if responses.send(surface.execute(request)).is_err() { break; }
                            }
                        }
                    }
                });
            })?;
        let output = Self {
            tx: Some(tx),
            rx,
            thread: Some(thread),
        };
        let selection = device_rx.recv().context("start Vulkan thread")??;
        control.set_property("openplayer-copy-uuid", selection.vulkan_uuid.as_str())?;
        control.set_property(
            "openplayer-copy-dxgi",
            selection.dxgi_index.to_string().as_str(),
        )?;
        Ok(output)
    }

    pub(super) fn execute(&self, request: Render) -> Result<Reply> {
        self.tx
            .as_ref()
            .context("Vulkan thread closed")?
            .blocking_send(request)
            .map_err(|_| anyhow::anyhow!("Vulkan thread stopped"))?;
        self.rx.recv().context("Vulkan renderer stopped")?
    }
}

impl Drop for VulkanThread {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
