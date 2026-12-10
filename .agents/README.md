# .agents

MassiveEQ is built with AI coding agents. This folder holds the instructions
they follow, kept in the repo so anyone can see how changes are checked.

## skills/verify-massiveeq

An end-to-end check of the Linux app, used to test changes to the editor and
the audio service on a real desktop. It:

- starts the editor and audio service in a private D-Bus session, without
  touching installed copies or real profiles
- drives the real GTK editor through the accessibility interface
- plays a test signal through an unused output and records the processed audio,
  to confirm an EQ change actually changes the sound
- saves screenshots and logs as evidence, then checks that everything it
  started has stopped

`SKILL.md` is the agent's instructions; the `.sh` and `.py` files are the
scenarios. A few scenarios need a local Wayland screenshot harness that isn't
in this repo yet. They read its location from `MEQ_DEVBOX`.
