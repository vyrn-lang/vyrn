# std/sound/sound-files

Reads sound files of any format that std reads: WAV, Ogg Vorbis, MP3 and FLAC.

The first bytes say which format it is, so the name of a file does not matter.

```vyrn
import { readFileBytes } from "std/files"
import { Mixer } from "std/sound"
import { openMusic, readSound } from "std/sound/sound-files"

fn start(mixer: modify Mixer) -> Bool {
    let Ok(song) = readFileBytes("music.ogg") else { return false }
    let Ok(music) = openMusic(song, again: true) else { return false }
    mixer.stream(music, volume: 0.5)

    let Ok(file) = readFileBytes("step.wav") else { return false }
    let Ok(step) = readSound(file) else { return false }
    mixer.play(mixer.add(step))
    return true
}
```

A program that needs only one format can import the module of that format instead. It is smaller
then, because this module brings every reader.

## readSound

```vyrn
fn readSound(file: consume Array<UInt8>, most: Int64 = 268435456) -> Result<Sound, NotSound>
```

Reads the whole of a short file, to play it as a clip. It takes at most `most` bytes of memory. A small
file can hold a long sound, so choose `most` for files from outside.

## openMusic

```vyrn
fn openMusic(file: consume Array<UInt8>, again: Bool = false) -> Result<any Source, NotSound>
```

Opens a file for `mixer.stream`. It is decoded while it plays, and starts anew at its end if `again`
is true. A WAV file is decoded at once.
