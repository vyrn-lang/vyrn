# std/sound/microphone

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
