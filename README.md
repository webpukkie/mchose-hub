# MCHOSE V9 Pro 2 EQ CLI

A native Rust command-line/TUI tool for reading and changing equalizer presets stored on the MCHOSE V9 Pro 2 headset through its 2.4 GHz USB receiver on Linux.

## Status

Project planning. The implementation will be added in a subsequent pull request.

## Planned scope

- Direct Linux `hidraw` access with no background service.
- List, read, switch, rename, and edit the headset's three 10-band EQ presets.
- No system-wide audio equalizer or PipeWire changes.
