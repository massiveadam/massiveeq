# Listening and live editing

MassiveEQ keeps the graph, audio audition, and saved profile separate. Dragging an EQ point or turning a knob previews its current value while the gesture is still in progress. A quiet period of 300 ms saves a completed edit; releasing a graph point starts that save timer. Live requests are coalesced at 35 ms and sent on a background worker, so compiling a profile or writing it does not block GTK input.

## Controls

TONE GEN in the footer plays and stops the tone. The menu beside it holds Sweep, the full-range sweep duration, a tone-cursor mode, the frequency and level, sine or pink noise and its band, ear selection, and corrections at the held frequency. Sweep moves logarithmically upward and stops at 20 kHz. Turning Sweep off holds the frequency while the tone continues. Closing the menu keeps the tone playing; turning TONE GEN off stops it. Tone cursor makes graph drags move the test frequency; turning it off returns the graph to normal EQ editing. Opening the text editor stops playback.

Bass is a broad shelf at 105 Hz, an ordinary parametric filter visible among the band chips. Tilt is a constant slope in dB per octave that pivots at 1 kHz and turns the whole response: positive is brighter, negative is warmer, and −0.5 dB/oct gives about +3 dB at 20 Hz and −2 dB at 20 kHz. Tilt is one setting on the profile rather than bands; saved profiles carry it as five ordinary shelf filters under a `# MassiveEQ tilt:` comment, so other Equalizer APO hosts play it unchanged. Both preserve IRs and other filters.

Undo and Redo restore complete EQ text and manual trim. A drag or a continuous burst of edits is one step. Ctrl+Z and Ctrl+Shift+Z work outside editable text fields, where native text undo takes precedence. History is bounded to 100 steps and resets when opening another profile or loading an IR.

In the A/B menu, Hear starting sound auditions the snapshot captured when a profile opens. Capture start replaces that snapshot with the current EQ. The reference and edited profile use a common clipping-safe estimated perceived level. This uses the same matching basis as the existing comparison bank. It does not measure SPL at the listener's ears. Changing the audition does not overwrite the edited profile.

## Level hold while the tone plays

Normal playback re-matches perceived loudness after every edit and adds safety attenuation to keep the estimated frequency-response peak at −1 dBFS. The estimate includes EQ, convolution and both stereo paths summing into each ear of a matrix BRIR. It cannot bound every transient waveform. A final sample-peak limiter therefore protects every processed profile after convolution, EQ and channel summing. It uses a common gain for both ears, caps samples at −1 dBFS, and releases over 100 ms without adding latency. Below the ceiling, with no previous overload still releasing, it applies unity gain. Plain engine bypass remains unmodified. This is digital sample-peak protection, not an oversampled true-peak measurement or protection against gain added downstream.

For a test tone, re-matching after each edit means a boost at one frequency turns every other frequency down, so the tone being compared against moves too. While TONE GEN plays, the editor sends the output gain from when the tone started as `hold_gain_db` in its live preview, and the service compiles both the edit and the starting sound at that gain instead of matching them (`hold_output_gain`). The gain drops only if the EQ peak would clip the tone itself, which plays at no more than −12 dBFS, so the held gain may exceed music's estimated safety by up to 11 dB. The output limiter catches music or notifications that exceed the ceiling during the hold. Comparison banks keep their own matching. Stopping the tone or opening another profile releases the hold.

## Curve context

The Curves menu has separate measurement and target details. Each stores source, fixture, compensation, named compensation baseline, and headphone type alongside the curve. Old curves remain usable with unknown context. Replacing a curve clears the previous provenance. Unknown fields never imply a match. Declared mismatches are shown, and user-declared matches are not verification of the underlying measurement. The graph calls the corrected overlay Predicted because it is the imported measurement plus the calculated EQ response, not a fresh acoustic measurement. Fixture names are compared through `fixture_key`, so "5128" and "B&K 5128" match and a 711 coupler against 5128 bounds is reported as a mismatch. Placements are combined by `measurement_field`: each is aligned to the first measurement's level, and per frequency the median, 25–75th and 5–95th percentiles are drawn.

Target ranges remain optional references. No third-party measurement database, target, range data, or smoothing algorithm is bundled; users import curves they have rights to use. The research link in curve details credits [Griffin Silver's Headphones.com write-up](https://headphones.com/blogs/features/what-headphone-sound-profiles-do-people-like). Its discussion of listener variation and fixture-specific compensation informed this treatment of imported data. MassiveEQ is not affiliated with Headphones.com or GraphWorks.

FIT BASS TO TARGET (`massiveeq_core::fit::fit_below`) fits up to four filters below 1 kHz. It aligns the curves as the graph does, then greedily picks the low shelf or peak (on a sixth-octave grid of frequencies and Qs, each at its least-squares gain) that most reduces the squared error below the cutoff plus twice any change above it, and refines every band's frequency, Q, and gain by coordinate descent. It stops when another band would cut the cost by less than 15%, or when the error is under a quarter decibel. Filters are evaluated at 48 kHz; below 1 kHz the difference from other rates is negligible. The bands it adds are ordinary parametric bands and one undo step.

## Ownership and recovery

`editing.rs` owns deterministic history and portable tone-shaping helpers. `live_client.rs` owns the coalescing worker queue, background status polling, tone retunes, completion delivery, and close-time save barrier. GTK owns the current document, graph preview, and controls.

The service's `PreviewProfile(id, request_json)` validates a draft and holds it in memory for five seconds after its last renewal. `EndPreview(id)` restores saved playback immediately. Normal `PutProfile` remains the persistence boundary. Requests cannot introduce convolution files through the preview API. The compiler still validates all asset paths and keeps clipping protection. Reference compilations are cached per rate, quantum capacity, and channel count. The cache is replaced when the reference changes or a new IR loads. Existing comparison banks retain their own candidate selection and common level while incorporating the edited candidate.

The editor renews live edits and tones every two seconds. A vanished editor leaves the saved profile intact; the service expires its live draft and independently stops an unrenewed tone. Closing the editor flushes the latest save before ending the preview. A service timeout or failed save leaves the window open with the error and the unsaved draft.

`latest_processor.rs` transfers ownership of the newest prepared processor through one atomic slot. Publishing replaces any unconsumed processor and destroys it on the control thread. Resuming idle audio takes the newest edit instead of exhausting a queue or replaying old edits. The audio callback crossfades over 8 ms and returns retired processors to the control thread. Allocation checks cover processing, crossfades, surround downmix, and resuming after 32 idle updates.

## Design choice

The alternative was to shorten the existing save delay and call PutProfile during every movement. That would repeatedly write profiles, run compilation on GTK's input thread, and still tie listening latency to persistence. The chosen transient-preview protocol gives the worker only the newest draft while retaining queued saves when profiles change. All processors are built on the control thread, and the existing audio engine crossfades them without allocating on its real-time thread.

The background service and editor must both be updated for the preview API. An older service can still save profiles, but cannot provide the new live-preview behavior.
