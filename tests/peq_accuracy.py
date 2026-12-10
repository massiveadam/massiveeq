#!/usr/bin/env python3
"""Measure PEQ impulse responses against an independent RBJ analog prototype."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import wave

import numpy as np


ARTICLE_TEXT = (Path(__file__).resolve().parents[1] /
                "crates/massiveeq-android/tests/fixtures/insert-deeper-audio.txt")


def article_bands():
    for line in ARTICLE_TEXT.read_text().splitlines():
        _, _, _, kind, _, hz, _, _, gain, _, _, q = line.split()
        yield kind, float(hz), float(gain), float(q)


ARTICLE = tuple(article_bands())
RATES = (32_000, 44_100, 48_000, 96_000, 192_000)
BLOCKS = (37, 256, 1024)
LIVE_RATES = (44_100, 48_000, 96_000)


def profile_text(left, right, preamps=(0.0, 0.0), disabled=()):
    lines = []
    same = left == right and preamps[0] == preamps[1]
    channels = [(None, left, preamps[0])] if same else list(zip(("L", "R"), (left, right), preamps))
    number = 1
    for ear, bands, preamp in channels:
        if ear:
            lines.append(f"Channel: {ear}")
        if preamp:
            lines.append(f"Preamp: {preamp} dB")
        for kind, hz, gain, q in bands:
            lines.append(f"Filter {number}: ON {kind} Fc {hz} Hz Gain {gain} dB Q {q}")
            number += 1
    for kind, hz, gain, q in disabled:
        lines.append(f"Filter {number}: OFF {kind} Fc {hz} Hz Gain {gain} dB Q {q}")
        number += 1
    return "\n".join(lines) + "\n"


def transfer(bands, frequencies, rate):
    """Evaluate H(s) at the prewarped digital frequencies, without biquad coefficients."""
    result = np.ones(frequencies.shape, dtype=np.complex128)
    for kind, hz, gain, q in bands:
        s = 1j * np.tan(np.pi * frequencies / rate) / np.tan(np.pi * hz / rate)
        square = s * s
        amp = 10 ** (gain / 40)
        if kind == "PK":
            result *= (square + amp * s / q + 1) / (square + s / (amp * q) + 1)
        elif kind in ("LSC", "HSC"):
            damping = np.sqrt(amp) * s / q
            low = square + damping + amp
            high = amp * square + damping + 1
            result *= amp * (low / high if kind == "LSC" else high / low)
        else:
            denominator = square + s / q + 1
            numerators = {"LPQ": 1, "HPQ": square, "BP": s / q,
                          "NO": square + 1, "AP": square - s / q + 1}
            result *= numerators[kind] / denominator
    return result


def case_profiles():
    dense = tuple(("PK", round(float(hz)), 3 if i % 2 else -3, 2 + i % 9)
                  for i, hz in enumerate(np.geomspace(23, 14_500, 64)))
    return {
        "article": (ARTICLE, ARTICLE, (0.0, 0.0), ()),
        "bass_cut": ((ARTICLE[5],), (ARTICLE[5],), (0.0, 0.0), ()),
        "shelf_q2": ((ARTICLE[6],), (ARTICLE[6],), (0.0, 0.0), ()),
        "edge_and_routing": (
            (("PK", 20, 12, 20), ("PK", 14_900, -15, 12)),
            (("HSC", 11_000, 5, 1.25), ("PK", 50, -9, 14)),
            (-8.0, -4.0), (("PK", 700, 20, 2),),
        ),
        "pass_notch_phase": (
            (("HPQ", 45, 0, 0.7071), ("NO", 930, 0, 10), ("AP", 1380, 0, 0.65)),
            (("LPQ", 15000, 0, 0.82), ("BP", 3000, 0, 1), ("AP", 500, 0, 5)),
            (0.0, 0.0), (),
        ),
        "dense64": (dense, dense[::-1], (-3.0, -3.0), ()),
    }


def db(signal):
    return 20 * np.log10(np.maximum(np.abs(signal), 1e-14))


def offline(probe, out):
    cases = case_profiles()
    records = []
    with tempfile.TemporaryDirectory(prefix="peq-", dir=out) as tmp:
        scratch = Path(tmp)
        profile = scratch / "probe.txt"
        for name, (left, right, preamps, disabled) in cases.items():
            profile.write_text(ARTICLE_TEXT.read_text() if name == "article"
                               else profile_text(left, right, preamps, disabled))
            for rate in RATES:
                frames = 1 << (rate * 4 - 1).bit_length()
                all_frequencies = np.fft.rfftfreq(frames, 1 / rate)
                audible = (all_frequencies >= 20) & (all_frequencies <= min(20_000, 0.49 * rate))
                frequencies = all_frequencies[audible]
                reference = np.vstack([transfer(ear, frequencies, rate) for ear in (left, right)]).T
                shape_db = db(reference)
                for block in BLOCKS:
                    analysis = json.loads(subprocess.check_output(
                        [*probe, str(rate), str(block), str(frames), str(profile), str(scratch)],
                        text=True,
                    ))
                    assert [ch["source_preamp_db"] for ch in analysis["channels"]] == list(preamps)
                    offset = np.array(preamps) + analysis["effective_gain_db"]
                    expected = reference * 10 ** (offset / 20)
                    amps = np.array([0.25, -0.25])
                    mask = db(expected) > -65
                    traces = []
                    record = {"case": name, "rate_hz": rate, "block_frames": block,
                              "gain_offset_db": offset.tolist(),
                              "loudness_match_db": analysis["match_gain_db"],
                              "safety_attenuation_db": analysis["safety_attenuation_db"],
                              "frequency_bins_per_ear": frequencies.size}
                    for engine in ("shared", "android"):
                        samples = np.fromfile(scratch / (engine + ".f32"), dtype="<f4").reshape(-1, 2)
                        assert samples.shape == (frames, 2) and np.isfinite(samples).all()
                        measured = np.fft.rfft(samples.astype(np.float64), axis=0)[audible] / amps
                        error = db(measured) - db(expected)
                        phase = np.angle(measured[mask] / expected[mask], deg=True)
                        record[engine] = {"max_error_db": float(np.max(np.abs(error[mask]))),
                                          "rms_error_db": float(np.sqrt(np.mean(error[mask] ** 2))),
                                          "max_phase_error_deg": float(np.max(np.abs(phase)))}
                        traces.append(samples)
                        if name == "article" and rate == 48_000 and block == 256 and engine == "android":
                            np.savetxt(out / "article-48k-response.csv",
                                       np.column_stack((frequencies, shape_db[:, 0], db(measured[:, 0]) - offset[0], error[:, 0])),
                                       delimiter=",", header="hz,reference_db,android_db,error_db", comments="")
                    record["pcm_bit_identical"] = np.array_equal(traces[0], traces[1])
                    records.append(record)
            worst = max(max(r[e]["max_error_db"] for e in ("shared", "android"))
                        for r in records if r["case"] == name)
            print(f"{name:18} {worst:.6f} dB max error across {len(RATES)*len(BLOCKS)} runs", flush=True)
    (out / "offline-results.json").write_text(json.dumps(records, indent=2) + "\n")
    peak = max(r[e]["max_error_db"] for r in records for e in ("shared", "android"))
    assert peak <= 0.01 and all(r["pcm_bit_identical"] for r in records), f"PEQ regression: {peak:.6f} dB"
    print(f"{len(records)} runs; maximum magnitude error {peak:.6f} dB; all PCM pairs identical")


def prepare_live(out):
    (out / "article.txt").write_bytes(ARTICLE_TEXT.read_bytes())
    for rate in LIVE_RATES:
        rng = np.random.default_rng(650)
        spectrum = np.exp(2j * np.pi * rng.random(rate // 2 + 1))
        spectrum[0] = spectrum[-1] = 0.0
        period = np.fft.irfft(spectrum, rate)
        period = np.rint(period * (8192 / np.max(np.abs(period)))).astype("<i2")
        samples = np.pad(np.tile(period, 7), (rate // 2, rate // 2))
        stereo = np.column_stack((samples, -samples))
        with wave.open(str(out / f"input-{rate}.wav"), "wb") as audio:
            audio.setparams((2, 2, rate, 0, "NONE", "not compressed"))
            audio.writeframes(stereo.tobytes())


def analyze_live(out):
    import warnings
    from scipy.io.wavfile import WavFileWarning, read

    def spectrum(file, rate):
        with warnings.catch_warnings():
            warnings.filterwarnings("ignore", message="Chunk [(]non-data[)] not understood.*", category=WavFileWarning)
            captured_rate, pcm = read(file)
        assert captured_rate == rate and pcm.ndim == 2 and pcm.shape[1] == 2, file
        assert np.isfinite(pcm).all()
        start = np.flatnonzero(np.max(np.abs(pcm), axis=1) > 0.003)
        assert start.size, f"Silent capture: {file}"
        offset = start[0] + 2 * rate
        periods = pcm[offset:offset + 3 * rate].reshape(3, rate, 2).astype(np.float64)
        spectra = np.fft.rfft(periods, axis=1)
        return np.sqrt(np.mean(np.abs(spectra) ** 2, axis=0))

    records = []
    for rate in LIVE_RATES:
        dry, wet = (spectrum(out / f"{mode}-{rate}.wav", rate) for mode in ("dry", "wet"))
        f = np.arange(20, min(20_000, int(rate * 0.49)) + 1)
        assert np.min(dry[f]) > 1e-3, "Dry capture has insufficient energy"
        reference = db(transfer(ARTICLE, f, rate))
        measured = db(wet[f] / dry[f])
        analysis = json.loads((out / f"analysis-{rate}.json").read_text())
        expected_offset = analysis["effective_gain_db"]
        error = measured - reference[:, None] - expected_offset
        def capture_counters(path):
            status = json.loads(path.read_text())["engine"]
            assert not status["errors"] and len(status["active"]) == 1, status
            active = status["active"][0]
            assert active["sample_rate"] == rate, active
            return {name: active[name] for name in ("invalid_buffers", "input_overflows", "output_underflows")}

        totals = capture_counters(out / f"status-{rate}.json")
        start = capture_counters(out / f"status-start-{rate}.json")
        stop = capture_counters(out / f"status-stop-{rate}.json")
        assert all(0 <= start[key] <= stop[key] <= totals[key] for key in totals)
        counters = {key: stop[key] - start[key] for key in totals}
        row = {"rate_hz": rate, "max_error_db": float(np.max(np.abs(error))),
               "rms_error_db": float(np.sqrt(np.mean(error ** 2))), "gain_offset_db": expected_offset,
               "steady_state_counters": counters, "total_counters": totals}
        records.append(row)
        print(f"PipeWire {rate}: {row['max_error_db']:.3g} dB max deviation, "
              f"steady-state counters {counters}, whole-run counters {totals}")
        np.savetxt(out / f"pipewire-{rate}-response.csv",
                   np.column_stack((f, reference, measured - expected_offset, error)),
                   delimiter=",", header="hz,reference_db,left_db,right_db,left_error_db,right_error_db", comments="")
    (out / "pipewire-results.json").write_text(json.dumps(records, indent=2) + "\n")
    assert all(r["max_error_db"] < 0.1 and not any(r["steady_state_counters"].values()) for r in records), records


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--probe", type=Path, help="Path to the built peq_probe example")
    mode.add_argument("--prepare-live", action="store_true")
    mode.add_argument("--analyze-live", action="store_true")
    parser.add_argument("--distrobox", help="Run the probe in this Distrobox container")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if args.prepare_live:
        prepare_live(out)
        return
    if args.analyze_live:
        analyze_live(out)
        return
    probe = [str(args.probe.resolve())]
    if args.distrobox:
        probe = ["distrobox", "enter", args.distrobox, "--", *probe]
    offline(probe, out)


if __name__ == "__main__":
    main()
