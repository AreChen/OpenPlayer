#![cfg(windows)]
use openplayer_renderer::{RenderContext, create_device};
use std::{thread::sleep, time::Duration};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};

#[test]
#[ignore = "requires a hardware D3D11 device and the pinned Windows libmpv"]
fn transparent_subtitles_clear_without_leaving_ink() -> anyhow::Result<()> {
    let (device, ctx) = create_device(None)?;
    let (render, mpv, _updates) = RenderContext::subtitle_layer(&device)?;
    // SAFETY: the test copies a same-sized BGRA render target to CPU-readable
    // staging memory and only inspects the mapped rows before unmapping.
    unsafe {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 640,
            Height: 360,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as _,
            ..Default::default()
        };
        let mut target = None;
        device.CreateTexture2D(&desc, None, Some(&mut target))?;
        let target = target.unwrap();
        let mut staging = None;
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                ..desc
            },
            None,
            Some(&mut staging),
        )?;
        let staging = staging.unwrap();
        for i in 0..5 {
            if i == 1 {
                mpv.command(
                    "osd-overlay",
                    &[
                        "99",
                        "ass-events",
                        r"{\an5\pos(320,180)\fs60\bord2}Test SUB 字幕",
                        "640",
                        "360",
                    ],
                )?;
            }
            if i == 3 {
                mpv.command("osd-overlay", &["99", "none", ""])?;
            }
            sleep(Duration::from_millis(150));
            let updated = render.updated();
            render.draw(&target)?;
            render.report_swap();
            ctx.CopyResource(&staging, &target);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let data =
                std::slice::from_raw_parts(map.pData.cast::<u8>(), map.RowPitch as usize * 360);
            let mut opaque = 0;
            for row in data.chunks_exact(map.RowPitch as usize) {
                for p in row[..640 * 4].as_chunks::<4>().0 {
                    assert!(p[..3].iter().all(|c| *c <= p[3]));
                    opaque += usize::from(p[3] != 0);
                }
            }
            eprintln!("overlay updated={updated} ink={opaque}");
            assert!(opaque < 640 * 360);
            assert_eq!(opaque > 0, i == 1 || i == 2);
            ctx.Unmap(&staging, 0);
        }
    }
    Ok(())
}
