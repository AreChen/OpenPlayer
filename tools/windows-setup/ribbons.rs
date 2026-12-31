// The build-time SVG and the moving highlights use identical cubic paths,
// expressed in the 740 × 416 layout's logical pixels.
pub fn ribbon(rising: bool, t: f32) -> [f32; 8] {
    if rising {
        [
            -22.,
            385. + 94. * t,
            198.,
            326. - 26. * t,
            210.,
            291. - 260. * t,
            362.,
            -60.,
        ]
    } else {
        [
            -20.,
            52. + 110. * t,
            146.,
            82. - 115. * t,
            132.,
            370. + 55. * t,
            465.,
            468. - 190. * t,
        ]
    }
}
