use massiveeq_android::engine::{Engine, Program};

const PROFILE: &str = include_str!("fixtures/insert-deeper-audio.txt");
const FREQUENCIES: [f64; 12] = [
    20.0, 38.0, 50.0, 65.0, 93.0, 100.0, 107.0, 200.0, 1_000.0, 4_000.0, 8_000.0, 16_000.0,
];

#[test]
fn seven_filter_profile_matches_the_rbj_reference() {
    // Values from the independent analog transfer functions in tests/peq_accuracy.py.
    // Relative to 1 kHz so the loudness and headroom policy doesn't affect this check.
    for (rate, expected_db) in [
        (
            44_100,
            [
                -4.149109, -4.960136, -1.858158, 0.975738, -2.982769, -6.834698, -4.011595,
                -4.453554, 0.0, -6.329645, -10.161420, -1.328123,
            ],
        ),
        (
            48_000,
            [
                -4.139431, -4.950474, -1.848511, 0.985363, -2.973195, -6.825120, -4.002042,
                -4.444174, 0.0, -6.317382, -10.212602, -1.451438,
            ],
        ),
    ] {
        const BLOCK: usize = 256;
        let engine = Engine::new(rate, BLOCK as u32).unwrap();
        engine
            .load(Program::Profile {
                text: PROFILE,
                profile_dir: std::env::temp_dir(),
                trim_db: 0.0,
                bypassed: false,
            })
            .unwrap();

        let mut input = [0i16; BLOCK * 2];
        let mut output = [0.0f32; BLOCK * 2];
        // Finish the profile crossfade while the input is silent.
        for _ in 0..8 {
            assert_eq!(unsafe { engine.process(&input, &mut output) }, output.len());
        }
        input[..2].copy_from_slice(&[8192, -8192]);
        let mut response = Vec::with_capacity((rate as usize).next_multiple_of(BLOCK) * 2);
        for _ in 0..(rate as usize).div_ceil(BLOCK) {
            assert_eq!(unsafe { engine.process(&input, &mut output) }, output.len());
            response.extend(output);
            input[..2].fill(0);
        }

        for ear in [0, 1] {
            let magnitude = |hz: f64| {
                let step = std::f64::consts::TAU * hz / f64::from(rate);
                let (mut real, mut imag) = (0.0_f64, 0.0_f64);
                for (n, &sample) in response[ear..].iter().step_by(2).enumerate() {
                    let (sin, cos) = (step * n as f64).sin_cos();
                    real += f64::from(sample) * cos;
                    imag += f64::from(sample) * sin;
                }
                real.hypot(imag)
            };
            let reference = magnitude(1_000.0);
            for (hz, expected) in FREQUENCIES.into_iter().zip(expected_db) {
                let actual = 20.0 * (magnitude(hz) / reference).log10();
                assert!(
                    (actual - expected).abs() < 0.01,
                    "{rate} Hz, ear {ear}, {hz} Hz: {actual:.6} dB vs {expected:.6} dB"
                );
            }
        }
    }
}
