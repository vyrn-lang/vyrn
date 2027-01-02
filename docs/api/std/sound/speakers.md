# std/sound/speakers

The machine's speakers, which play what a mixer of `std/sound` makes.

A program calls `speakers.play(mixer)` once a frame. That sends what the program asked of the
mixer to a thread of its own, which mixes 20 to 40 ms ahead of what is heard. So the sound goes
on if a frame takes long.

A third thread looks around in the space of the mixer, if it has one. In a page the worker that mixes
does that too.

Where no thread can start, as under `vyrn run --profile`, `play` itself mixes 100 ms ahead. A
frame that takes longer is then heard as a pause.

The sound goes through SDL 3, which a program finds beside itself or among the system's
libraries when it opens the speakers.

In a web page a second instance of the program mixes in a worker. Serve `vyrn-sound.js` beside
`wasi-min.js`. A browser plays nothing before the user's first click or key, and the sounds wait
for it.

## NoSoundLibrary

```vyrn
type NoSoundLibrary = {  }
```

The machine has no SDL 3.

## NoSpeakers

```vyrn
type NoSpeakers = { why: String }
```

The system gave the program no speakers, and why.

## SpeakersInUse

```vyrn
type SpeakersInUse = {  }
```

The program has the speakers open already.

## SpeakersError

```vyrn
type SpeakersError = NoSoundLibrary | NoSpeakers | SpeakersInUse
```

## Speakers

```vyrn
type Speakers = { id: Int64, mixing: Option<Channel<Asked, Ended>> }
```

The open speakers. Their release ends the sound.

## vyrnSoundMix

```vyrn
export extern fn vyrnSoundMix(channel: Int32, n: Int64) -> Unit
```

Mixes the next `n` frames in the second instance of a page. `web/vyrn-sound.js` calls it.

## Speakers.open

```vyrn
fn Speakers.open() -> Result<Speakers, SpeakersError>
```

Opens the default speakers of the system. A program has them open once at a time.

## Speakers.play

```vyrn
fn Speakers.play(self: Speakers, mixer: modify Mixer) -> Unit
```

Brings what is heard up to date with `mixer`. Call it once a frame, with the same mixer each
time. A new mixer takes the place of the one before, whose sounds end. Traps for a mixer that
has lost its place.

## Speakers.finish

```vyrn
fn Speakers.finish(self: Speakers, mixer: modify Mixer) -> Unit
```

Plays on until each sound of `mixer` that ends by itself was heard. A program whose last act
is a sound calls it before it ends. Sounds that repeat, paused ones and those at speed 0 are not
waited for. A source that never ends is: stop it first.
