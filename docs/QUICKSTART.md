# NOVOX — Quick Start

NOVOX converts a single sung note into MIDI Note On/Off messages and optional
continuous Pitch Bend. Audio analysis is local; no account or network connection
is required during normal use.

## Requirements

- Windows 10/11 x64 or Linux x64.
- A working microphone or audio input.
- A MIDI destination: a DAW input, a virtual MIDI port or an external MIDI
  interface/instrument.
- A virtual instrument or hardware synthesizer on the receiving side if you
  want to hear the notes.

On Linux, the ALSA runtime library and the desktop's X11/Wayland/OpenGL runtime
libraries must be available. Fedora systems normally provide these through
`alsa-lib` and the desktop environment; Debian/Ubuntu systems use
`libasound2` and their desktop runtime packages.

## First launch

1. Download the package for your operating system and extract it.
2. Launch `novox.exe` on Windows or run `./novox` on Linux.
3. Open **Áudio** and choose the microphone/input device.
4. Choose a sample rate supported by that device (48 kHz is a good starting
   point). Set the channel count to a supported layout; if mono is unavailable,
   use the device's default/stereo channel layout.
5. Start with a 256-frame buffer. Smaller buffers may reduce latency but can
   increase CPU load or cause dropouts on some devices.
6. Open **MIDI** and select the output endpoint used by your DAW or instrument.
7. Set the MIDI channel and Pitch Bend range. The receiving instrument must use
   the same Pitch Bend range.
8. Return to **Visão geral** and press **Iniciar**.
9. Sing one clear, sustained note. The live monitor displays the detected note,
   frequency, confidence and input level.
10. Press **Parar** to stop capture and release the MIDI connection.

The Start control remains unavailable until a MIDI output is selected. If the
requested audio buffer or channel layout is not supported, NOVOX retries with
the device's default buffer and then its default channel layout while keeping
the selected sample rate.

## Recommended setup

- Use a quiet room and place the microphone consistently.
- Begin with sustained single notes in a comfortable register.
- Avoid clipping; keep the input meter below full scale.
- For clean tracking, sing one pitch at a time rather than chords.
- Match the Pitch Bend range on both NOVOX and the receiving synthesizer.
- A 48 kHz sample rate and 256-frame audio buffer are sensible initial values;
  hardware support and latency vary by device and driver.

## MIDI destination

NOVOX sends MIDI to an output exposed by the operating system. Some DAWs expose
their own MIDI endpoints; otherwise install and configure a virtual MIDI port
separately. NOVOX does not bundle or install virtual MIDI drivers.

## Troubleshooting

**No audio input is listed**
- Check microphone permissions and operating-system sound settings.
- Confirm the device is enabled and available to other applications.
- Press the device refresh control after connecting the hardware.

**Audio starts but no note is detected**
- Sing one sustained note; NOVOX is monophonic.
- Check the input meter and avoid very quiet signals or clipping.
- Reduce room noise and try a different supported input channel layout.

**Audio fails to start**
- Choose a sample rate supported by the selected input device.
- If the device rejects the requested channel count or buffer, NOVOX retries
  with its default buffer and channel layout. If it still fails, select another
  supported sample rate or device.

**No MIDI reaches the DAW**
- Confirm NOVOX is connected to the same MIDI endpoint the DAW is listening to.
- Confirm the receiving track is armed/enabled and the correct instrument is
  loaded.
- Refresh the MIDI device list after creating or connecting a virtual port.

**Pitch Bend sounds out of tune**
- Set the receiving instrument's Pitch Bend range to the same number of
  semitones configured in NOVOX.

## Technical limitations

- Pitch tracking is monophonic and does not separate chords or multiple voices.
- Audio is analyzed in blocks; MIDI output is asynchronous and not sample-accurate.
- Automated tests use deterministic synthetic audio. They cannot certify every
  physical microphone, driver, MIDI endpoint or DAW configuration.
