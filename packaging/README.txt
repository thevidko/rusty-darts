Rusty Darts
===========

A darts scorer: throw at a real board, call your score out loud in
English, and the app keeps score, reads it back and tracks statistics.
Everything runs offline. Microphone audio never leaves the computer.

Running
  Linux:    ./rusty-darts   (optional: ./install-desktop-entry.sh adds a
            launcher entry and icon for your user)
  Windows:  Start menu > Rusty Darts

What is included
  resources/models/   the small English speech model (Vosk)
  resources/voices/   two caller voices (British English, female and male)
  resources/vosk/     the Vosk speech recognition library

Larger speech models can be downloaded from inside the app; that is the
only time the app uses the network, and only when you start it.

Your data
  Linux:    $XDG_DATA_HOME/rusty-darts (usually ~/.local/share/rusty-darts)
  Windows:  %APPDATA%\rusty-darts
  It holds the database, downloaded models and your own voice packs.
  Removing the app does not delete it unless you ask the uninstaller to.

Licences
  LICENSE.md        Rusty Darts (code: MIT OR Apache-2.0; name and artwork
                    reserved)
  THIRD_PARTY.md    every bundled model, voice, font and library
  licenses/         the full licence texts and attributions
