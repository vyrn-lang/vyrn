# std/sound/mp3

Reads music and short sounds from MP3 files: layer III of MPEG 1, 2 and 2.5.

```vyrn
import { readFileBytes } from "std/files"
import { Mixer } from "std/sound"
import { Mp3File } from "std/sound/mp3"

fn playMusic(mixer: modify Mixer) -> Bool {
    let Ok(file) = readFileBytes("music.mp3") else { return false }
    let Ok(music) = Mp3File.open(file, again: true) else { return false }
    mixer.stream(music, volume: 0.5)
    return true
}
```

The silence that an encoder adds at both ends is left out if the file says how long it is, so a song
that starts again does so without a gap.

## Mp3File

```vyrn
type Mp3File = { decoder: Mp3Decoder }
```

A file that plays from its start to its end, as a `Source` for `mixer.stream`.

## Mp3File.open

```vyrn
fn Mp3File.open(file: consume Array<UInt8>, again: Bool = false) -> Result<Mp3File, NotSound>
```

Reads the head of `file`. The music is decoded while it plays, and starts anew at its end if
`again` is true.

## Mp3File.sound

```vyrn
fn Mp3File.sound(file: consume Array<UInt8>, most: Int64 = 268435456) -> Result<Sound, NotSound>
```

The whole of a short file, to play it as a clip. It takes at most `most` bytes of memory. A small
file can hold a long sound, so choose `most` for files from outside.

## Mp3File.duration

```vyrn
fn Mp3File.duration(self: Mp3File) -> Duration
```

How long the file plays once.
