# std/sound/flac

FLAC files: music and sounds stored without any loss.

```vyrn
import { readFileBytes } from "std/files"
import { Mixer } from "std/sound"
import { FlacFile } from "std/sound/flac"

fn playMusic(mixer: modify Mixer) -> Bool {
    let Ok(file) = readFileBytes("music.flac") else { return false }
    let Ok(music) = FlacFile.open(file, again: true) else { return false }
    mixer.stream(music, volume: 0.5)
    return true
}
```

Files of one or two channels are read, with samples of 4 to 32 bits.

## FlacFile

```vyrn
type FlacFile = { data: Array<UInt8>, hertz: Int64, channels: Int64, bits: Int64, step: Int64, start: Int64, at: Int64, place: Int64, given: Int64, total: Int64, again: Bool, patience: Int64, sums: Array<Int64> }
```

A file that plays from its start to its end, as a `Source` for `mixer.stream`.

### `bits: Int64`

The bits of a sample.

### `step: Int64`

The frames of each block but the last, if all have as many.

### `place: Int64`

The first frame of the next block, counted as the file does.

### `patience: Int64`

The frames that damaged blocks may still cost.

### `sums: Array<Int64>`

What each byte does to the sum at the end of a block.

## FlacFile.open

```vyrn
fn FlacFile.open(file: consume Array<UInt8>, again: Bool = false) -> Result<FlacFile, NotSound>
```

Reads the head of `file`. The music is decoded while it plays, and starts anew at its end if
`again` is true.

## FlacFile.sound

```vyrn
fn FlacFile.sound(file: consume Array<UInt8>, most: Int64 = 268435456) -> Result<Sound, NotSound>
```

The whole of a short file, to play it as a clip. It takes at most `most` bytes of memory. A small
file can hold a long sound, so choose `most` for files from outside.

## FlacFile.duration

```vyrn
fn FlacFile.duration(self: FlacFile) -> Duration
```

How long the file plays once.

## FlacFile.sum

```vyrn
fn FlacFile.sum(self: FlacFile, from: Int64, to: Int64) -> Int64
```

The sum of the bytes from `from` to `to`, which is 0 for a block with its own sum at its end.

## FlacFile.headAt

```vyrn
fn FlacFile.headAt(self: FlacFile, at: Int64) -> Option<Head>
```

The head at `at`, if one is there that fits the file.

## FlacFile.find

```vyrn
fn FlacFile.find(modify self: FlacFile) -> Option<Head>
```

Goes to the next head.

## FlacFile.block

```vyrn
fn FlacFile.block(modify self: FlacFile, h: Head) -> Array<Float32>
```

The samples of the block with head `h`, or none if it is damaged.
