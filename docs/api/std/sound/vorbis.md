# std/sound/vorbis

Ogg Vorbis files, read from the Vorbis I specification.

```vyrn
import { readFileBytes } from "std/files"
import { Mixer } from "std/sound"
import { VorbisFile } from "std/sound/vorbis"

fn playMusic(mixer: modify Mixer) -> Bool {
    let Ok(file) = readFileBytes("music.ogg") else { return false }
    let Ok(music) = VorbisFile.open(file, again: true) else { return false }
    mixer.stream(music, volume: 0.5)
    return true
}
```

A file has one or two channels. Of a file with several streams, the first is read.

## VorbisFile

```vyrn
type VorbisFile = { decoder: Decoder }
```

A file that plays from its start to its end, as a `Source` for `mixer.stream`.

## VorbisFile.open

```vyrn
fn VorbisFile.open(file: consume Array<UInt8>, again: Bool = false) -> Result<VorbisFile, NotSound>
```

Reads the head of `file`. The music is decoded while it plays, and starts anew at its end if
`again` is true.

## VorbisFile.sound

```vyrn
fn VorbisFile.sound(file: consume Array<UInt8>, most: Int64 = 268435456) -> Result<Sound, NotSound>
```

The whole of a short file, to play it as a clip. It takes at most `most` bytes of memory. A small
file can hold a long sound, so choose `most` for files from outside.

## VorbisFile.duration

```vyrn
fn VorbisFile.duration(self: VorbisFile) -> Duration
```

How long the file plays once.
