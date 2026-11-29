# Personal EQ: a four-step workflow

A measurement shows how a headphone behaves on a test fixture. Your head is
not that fixture. Bass behaves much the same on every head once the headphone
seals, so a measurement is a good guide there. Treble varies a lot between
heads and between placements, and a measurement can't tell you where your
own peaks and dips fall. The steps below use each source where it is
reliable: the measurement for the bass, your ears for the treble, and music
for the overall balance.

This order follows the approach Golden Sound demonstrates in
[Headphones.com's EQ tutorial](https://www.youtube.com/watch?v=zZjmd0we3hE).
The video uses their own GraphWorks EQ app; this guide maps the same ideas onto
MassiveEQ's controls. MassiveEQ is not affiliated with Headphones.com (see
[MassiveEQ and other projects](../README.md#massiveeq-and-other-projects)).

You need a profile assigned to your headphones. A measurement and a target are
optional, but step 1 uses them.

## 1. Correct the bass from the measurement

1. Open **CURVES**. Load a measurement of your headphone with
   **Measurements…**, and a target line or target range with **Load target or
   bounds…**. Use files you have the rights to use, such as your own
   measurements or AutoEQ data.
2. Select **FIT BASS TO TARGET**. MassiveEQ adds up to four bands (a low shelf
   and peaks) that bring the measurement to the target below 1 kHz. Against a
   range, it fits the middle of the range. It does not touch the treble, and
   the status line reports how close the fit came.
3. If the headphone has a large tuning problem above that, such as a big
   midrange hump or a harsh treble shelf, fix it with a broad band now, so it
   doesn't distract you in step 2.

**Undo** (`Ctrl+Z`) removes all the fitted bands in one step. Without a
measurement, set the bass by ear with the **Bass** knob instead.

## 2. Personalize the treble by ear

This step finds the narrow peaks and dips that occur on your head, which no
measurement shows.

1. In **CURVES**, turn off **Show curves**, so the measurement doesn't pull
   your judgement. The EQ curve stays visible.
2. Select **TONE GEN** and open the menu beside it. Choose **Sine**, set a
   quiet level, and start around 1 kHz.
3. Turn on **Sweep**, or drag the frequency slowly upward through the treble.
   Listen for tones that suddenly jump out (a peak) or fall away (a dip).
   Don't try to make every tone equally loud; judging loudness across
   frequencies is unreliable. Only catch the obvious spots.
4. When you hear one, stop the sweep and use **−3 / −1 dB** for a peak or
   **+1 / +3 dB** for a dip. MassiveEQ adds a peak filter at that frequency,
   or adjusts the one already there. Its width follows the frequency (shown
   in the panel, about Q 4 in the upper treble); fine-tune it on the graph by
   dragging the node or scrolling over it to change Q. Boosts stop at +3 dB:
   a dip is harder to hear than a peak of the same size, so fill dips gently.
5. Sweep again until nothing obvious stands out. Most of the improvement comes
   from the few largest problems; the small wiggles aren't worth chasing.

If one ear behaves differently, set the band to **L** or **R** in its panel and
choose **Left** or **Right** in the tone menu to check each ear on its own.

## 3. Set the overall balance with Tilt

Play music you know well. Turn **Tilt** (in the footer) until the overall
balance sounds natural: negative is warmer, positive is brighter. Tilt pivots
at 1 kHz and turns the whole response, so a little goes a long way. Hold
**Shift** while dragging for finer steps.

## 4. Adjust to taste

Now add broad, gentle bands for preference: more sub-bass, a slightly leaner
midbass, a touch of presence or air. Use low Q values (wide bands) and small
gains. Turn **Show curves** back on to see where the result sits against your
target range. Inside the range is a sound starting point, not a rule.

## Compare and keep it safe

- **A/B → Hear starting sound** plays the profile as it was when you opened
  it, at a matched level, so you can tell whether the edit is better rather
  than just louder. Level-matched banks of 2–9 profiles let you compare
  versions; `Alt+1`…`Alt+9` switch between them.
- MassiveEQ manages headroom on its own: the preamp, loudness matching, and a
  −1 dBFS limiter keep boosts from clipping. Use the **Output** knob for any
  remaining trim.
- Every change saves automatically. **Duplicate** in the profile menu keeps a
  copy before you experiment.
