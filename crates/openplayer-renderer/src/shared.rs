//! D3D11 broker-owned render target. Reuse one allocation until size or
//! pixel format changes. The host never opens a worker-provided GPU handle.
use anyhow::{Context, Result, ensure};
use openplayer_isolation::Process;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{
            Direct3D11::*,
            Dxgi::{
                Common::*, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIKeyedMutex,
                IDXGIResource1,
            },
        },
    },
    core::{Interface, PCWSTR},
};

pub struct SharedTexture {
    id: u64,
    desc: D3D11_TEXTURE2D_DESC,
    resource: ID3D11Texture2D,
    lock: IDXGIKeyedMutex,
    handle: OwnedHandle,
}

impl SharedTexture {
    pub fn allocate(
        device: &ID3D11Device,
        process: &Process,
        desc: D3D11_TEXTURE2D_DESC,
    ) -> Result<(Self, usize)> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: desc.Width,
            Height: desc.Height,
            Format: desc.Format,
            MipLevels: 1,
            ArraySize: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX)
                .0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let resource = texture.context("no D3D11 shared texture")?;
        let dxgi: IDXGIResource1 = resource.cast()?;
        let handle = unsafe {
            OwnedHandle::from_raw_handle(
                dxgi.CreateSharedHandle(
                    None,
                    (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                    PCWSTR::null(),
                )?
                .0,
            )
        };
        let remote = process.duplicate(handle.as_handle())?;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok((
            Self {
                id,
                desc,
                lock: resource.cast()?,
                resource,
                handle,
            },
            remote,
        ))
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub(super) fn description(&self) -> D3D11_TEXTURE2D_DESC {
        self.desc
    }

    pub fn share(&self, process: &Process) -> Result<usize> {
        ensure!(self.id != 0, "only the broker can grant a render target");
        process.duplicate(self.handle.as_handle())
    }

    pub fn inspect<T>(&self, read: impl FnOnce(&ID3D11Texture2D) -> Result<T>) -> Result<T> {
        self.locked(0, 0, read)
    }

    /// # Safety
    /// This must run in the isolated worker with a fresh NT handle transferred
    /// by the broker for this texture. Ownership transfers even on failure.
    pub unsafe fn receive(device: &ID3D11Device, handle: usize) -> Result<Self> {
        let handle = unsafe { OwnedHandle::from_raw_handle(handle as _) };
        let newer: ID3D11Device1 = device.cast()?;
        let resource: ID3D11Texture2D =
            unsafe { newer.OpenSharedResource1(HANDLE(handle.as_raw_handle()))? };
        Ok(Self {
            id: 0,
            desc: Self::describe(&resource),
            lock: resource.cast()?,
            resource,
            handle,
        })
    }

    pub fn describe(texture: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
        let mut desc = Default::default();
        unsafe { texture.GetDesc(&mut desc) };
        desc
    }

    pub fn matches(&self, desc: &D3D11_TEXTURE2D_DESC) -> bool {
        self.desc.Width == desc.Width
            && self.desc.Height == desc.Height
            && self.desc.Format == desc.Format
    }

    /// WAIT_ABANDONED and WAIT_TIMEOUT aren't negative HRESULTs. Check for
    /// S_OK explicitly and refuse to copy pixels after a stalled producer.
    fn locked<T>(
        &self,
        from: u64,
        to: u64,
        f: impl FnOnce(&ID3D11Texture2D) -> Result<T>,
    ) -> Result<T> {
        let result = unsafe { (self.lock.vtable().AcquireSync)(self.lock.as_raw(), from, 750) };
        ensure!(result.0 == 0, "shared texture unavailable ({result:?})");
        let result = f(&self.resource);
        unsafe { self.lock.ReleaseSync(to)? };
        result
    }

    pub fn produce<T>(&self, f: impl FnOnce(&ID3D11Texture2D) -> Result<T>) -> Result<T> {
        self.locked(0, 1, f)
    }

    pub fn consume<T>(&self, f: impl FnOnce(&ID3D11Texture2D) -> Result<T>) -> Result<T> {
        self.locked(1, 0, f)
    }
}
