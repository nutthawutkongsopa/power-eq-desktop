//! Built-in presets, read from the original's preset table (see MECHANICS.md in power-eq-android "Built-in presets").

use crate::dsp::*;

fn graphic(name: &str, g: [f32; 10], bass: f32, treble: f32, preamp_lin: f32) -> Preset {
    Preset {
        name: name.into(),
        built_in: true,
        parametric: false,
        ff: TEN.to_vec(),
        gg: g.iter().map(|v| v * GAIN_DB).collect(),
        bands: Vec::new(),
        bass: bass * BASS_MAX_DB,
        treble: treble * TREBLE_MAX_DB,
        preamp: 20.0 * preamp_lin.max(1e-4).log10(),
    }
}

fn param(name: &str, bands: Vec<Band>, bass: f32, treble: f32) -> Preset {
    Preset { name: name.into(), built_in: true, parametric: true, ff: Vec::new(), gg: Vec::new(), bands, bass, treble, preamp: 0.0 }
}

pub fn all() -> Vec<Preset> {
    let lows = 8.0 / 15.0 * BASS_MAX_DB;
    vec![
        graphic("Bass", [0.39, 0.39, 0.2, 0.0, -0.1, -0.1, 0.0, 0.0, 0.0, 0.0], 0.15, 0.0, 1.0),
        graphic("Bass Extreme", [0.4, 0.4, 0.33, 0.0, -0.1, -0.1, 0.0, 0.0, 0.0, 0.0], 0.60, 0.0, 0.8),
        graphic("Bass & Treble", [0.39, 0.39, 0.2, 0.0, -0.1, -0.1, 0.0, 0.1, 0.39, 0.39], 0.15, 0.20, 1.0),
        graphic("Treble", [-0.2, -0.2, -0.2, -0.2, -0.1, -0.1, 0.0, 0.42, 0.64, 0.82], 0.0, 0.0, 1.0),
        graphic("Flat", [0.0; 10], 0.0, 0.0, 1.0),
        graphic("Classical", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -0.2, -0.2, -0.2, -0.3], 0.0, 0.0, 1.0),
        graphic("Dance", [0.39, 0.21, 0.141, 0.0, 0.0, -0.178, -0.132, -0.146, -0.04, 0.007], 0.0, 0.0, 1.0),
        graphic("Rock", [0.39, 0.213, 0.086, -0.199, -0.15, 0.15, 0.24, 0.39, 0.39, 0.39], 0.0, 0.0, 1.0),
        graphic("Techno", [0.39, 0.39, 0.0, -0.19, -0.143, 0.0, 0.24, 0.492, 0.516, 0.499], 0.0, 0.0, 1.0),
        graphic("Phone Speaker", [-0.19, -0.19, 0.169, 0.241, 0.317, 0.312, 0.399, 0.3999, 0.2, 0.2], 0.0, 0.0, 1.6),
        graphic("Live", [-0.30, -0.25, 0.15, 0.15, 0.15, 0.15, 0.14, 0.1, 0.1, 0.1], 0.0, 0.0, 1.0),
        graphic("Middle", [-0.30, -0.3, -0.1, 0.1, 0.3, 0.3, 0.1, 0.0, -0.3, -0.4], 0.0, 0.0, 1.0),
        graphic("Pop", [0.1, 0.3, 0.39, 0.2, 0.1, 0.0, 0.0, 0.0, 0.1, 0.2], 0.0, 0.0, 1.0),
        graphic("Soft", [0.3691548, 0.1653552, 0.058627367, -0.17592722, -0.3307554, -0.70558697, -0.8295697, -0.8890234, -0.7044911, -0.44787562], 0.0, 0.0, 1.0),
        graphic("Soft Bass", [0.2, 0.2, 0.2, 0.0, -0.2, -0.2, 0.0, 0.0, 0.0, 0.0], 0.0, 0.0, 1.0),
        graphic("Soft Treble", [0.0, 0.0, -0.3, -0.3, -0.3, -0.3, -0.2, 0.0, 0.3, 0.3], 0.0, 0.0, 1.0),
        param("Bass & Treble (Parametric)", vec![Band::new(LOW_PASS, 100.0, 1.03, 10.5), Band::new(HIGH_PASS, 8000.0, 0.83, 6.2)], 0.0, 0.0),
        param("Punchy Bass", vec![Band::new(LOW_PASS, 142.0, 1.99, 10.5)], 0.0, 0.0),
        param("Soft Bass (Parametric)", vec![Band::new(LOW_SHELF, 131.0, 0.97, 6.3)], 0.0, 0.0),
        param("Clarity", vec![Band::new(HIGH_PASS, 3350.0, 1.25, 6.0)], 0.0, 0.0),
        param("Middle (Parametric)", vec![Band::new(BAND_PASS, 1500.0, 0.72, 9.0), Band::new(LOW_SHELF, 200.0, 1.01, -3.8), Band::new(HIGH_SHELF, 12000.0, 0.6, -5.4)], 0.0, 0.0),
        param("Voice", vec![
            Band::new(BAND_PASS, 505.0, 1.32, 3.0), Band::new(BAND_PASS, 1450.0, 1.022, 6.0),
            Band::new(LOW_PASS, 56.0, 1.05, -12.9), Band::new(HIGH_PASS, 8500.0, 0.83, -5.9),
        ], 0.0, 0.0),
        param("Tone: Lows", Vec::new(), lows, 0.0),
        param("Tone: Highs", Vec::new(), 0.0, 6.0),
        param("Tone: Lows & Highs", Vec::new(), lows, 6.0),
    ]
}
