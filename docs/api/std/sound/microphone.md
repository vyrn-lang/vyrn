# std/sound/microphone

The machine's microphone, whose sound a program gets as samples.

```vyrn
import { writeFile } from "std/files"
import { Sound } from "std/sound"
import { Microphone } from "std/sound/microphone"
import { sleep } from "std/task"
import { Duration } from "std/time/duration"

fn main() -> Int64 {
    let Ok(microphone) = await Microphone.open() else { return 1 }
    await sleep(Duration.seconds(3))
    let voice = Sound.mono(48000, microphone.take())
    let Ok(_) = writeFile("voice.wav", voice.toWav()) else { return 1 }
    return 0
}
```

A browser asks the user first, and `open` waits for the answer. It is also asked to remove what the
speakers play. A native program hears that too.

The sound comes through SDL 3, as that of `std/sound/speakers` goes. In a web page, serve
`vyrn-microphone.js` beside `wasi-min.js`.

## NoRecordingLibrary

```vyrn
type NoRecordingLibrary = {  }
```

The machine has no SDL 3.

## NoMicrophone

```vyrn
type NoMicrophone = { why: String }
```

The system or the user gave the program no microphone, and why.

## MicrophoneInUse

```vyrn
type MicrophoneInUse = {  }
```

The program has the microphone open already.

## MicrophoneError

```vyrn
type MicrophoneError = NoRecordingLibrary | NoMicrophone | MicrophoneInUse
```

## Microphone

```vyrn
type Microphone = { id: Int64 }
```

The open microphone. Its release ends the recording.

## Microphone.open

```vyrn
fn Microphone.open() -> Result<Microphone, MicrophoneError>
```

Opens the default microphone of the system. A program has it open once at a time.

## Microphone.take

```vyrn
fn Microphone.take(self: Microphone) -> Array<Float32>
```

What was heard since the last call, 48,000 samples a second from -1 to 1. It keeps at most the
last ten seconds.
