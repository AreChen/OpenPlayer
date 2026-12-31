//! Rasterize the original vector at 200% on the build machine. Neither an SVG
//! parser nor a browser is linked into the NSIS plug-in.
mod ribbons;
use resvg::{tiny_skia::Pixmap, usvg};
use std::{env, fmt::Write as _, fs, path::PathBuf};

const LOGO: &str = "../../apps/desktop/native/icons/openplayer-logo-transparent.svg";

fn main() {
    println!("cargo:rerun-if-changed={LOGO}");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=ribbons.rs");
    let mut svg = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="740" height="416">
    <defs>
      <linearGradient id="bg" x2=".68" y2=".8">
        <stop stop-color="#31261e"/><stop offset=".48" stop-color="#1c1918"/>
        <stop offset=".83" stop-color="#121314"/><stop offset="1" stop-color="#161719"/>
      </linearGradient>
      <radialGradient id="haze"><stop stop-color="#b9773c" stop-opacity=".32"/>
        <stop offset=".89" stop-color="#ba773d" stop-opacity=".015"/><stop offset="1" stop-color="#a9703b" stop-opacity="0"/>
      </radialGradient>
      <linearGradient id="stroke" x2=".96" y2=".22">
        <stop stop-color="#efae57" stop-opacity=".37"/><stop offset=".35" stop-color="#eea454" stop-opacity=".54"/>
        <stop offset=".71" stop-color="#c98442" stop-opacity=".16"/><stop offset="1" stop-color="#d29e61" stop-opacity="0"/>
      </linearGradient>
      <radialGradient id="glow"><stop stop-color="#ecac58" stop-opacity=".26"/><stop offset="1" stop-color="#e58128" stop-opacity="0"/></radialGradient>
    </defs>
    <rect width="740" height="416" fill="url(#bg)"/>
    <ellipse cx="33" cy="154" rx="359" ry="401" fill="url(#haze)"/>
    <ellipse cx="135" cy="334" rx="126" ry="12" fill="url(#glow)"/>
    <g fill="none" stroke="url(#stroke)" stroke-width=".67">"##,
    );
    for (rising, count, opacity, fade) in [(false, 36, 0.59, 0.5), (true, 42, 0.66, 0.62)] {
        for i in 0..count {
            let t = i as f32 / (count - 1) as f32;
            let [x, y, a, b, c, d, e, f] = ribbons::ribbon(rising, t);
            write!(
                svg,
                r#"<path opacity="{}" d="M{x} {y}C{a} {b} {c} {d} {e} {f}"/>"#,
                opacity - t * fade
            )
            .unwrap();
        }
    }
    // The one-unit stroke is centered on a half-unit inset, so its outer
    // contour coincides with the 22-unit alpha mask in the window compositor.
    svg.push_str(r##"</g><rect x=".5" y=".5" width="739" height="415" rx="21.5" fill="none" stroke="#ffffff" stroke-opacity=".13"/></svg>"##);
    let options = usvg::Options::default();
    let mut canvas = Pixmap::new(1480, 832).unwrap();
    let bg = usvg::Tree::from_str(&svg, &options).unwrap();
    let logo = usvg::Tree::from_data(&fs::read(LOGO).unwrap(), &options).unwrap();
    resvg::render(
        &bg,
        usvg::Transform::from_scale(2., 2.),
        &mut canvas.as_mut(),
    );
    let mut mark = Pixmap::new(1480, 832).unwrap();
    resvg::render(
        &logo,
        usvg::Transform::from_row(
            418. / logo.size().width(),
            0.,
            0.,
            418. / logo.size().height(),
            92.,
            190.,
        ),
        &mut mark.as_mut(),
    );
    // A BI_RGB bitmap only uses BGR. Keep the background's warm channel
    // difference in the spare byte so we can recolor it without tinting
    // the gold logo (including its partially transparent edges).
    let mut pixels = canvas.take();
    for (pixel, logo) in pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(mark.data().as_chunks::<4>().0)
    {
        let visible = |v: u8| ((u16::from(v) * u16::from(255 - logo[3]) + 127) / 255) as u8;
        let [red, green, blue, _] = pixel.map(visible);
        *pixel = [
            blue + logo[2],
            green + logo[1],
            red + logo[0],
            red.saturating_sub(blue),
        ];
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("setup.bgra"),
        pixels,
    )
    .unwrap();
}
