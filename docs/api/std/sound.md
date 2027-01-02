# std/sound

Sounds, and a mixer that plays many at once. `std/sound/speakers` lets them be heard.

```vyrn
import { readFileBytes } from "std/files"
import { Mixer, Sound } from "std/sound"
import { Speakers } from "std/sound/speakers"

fn main() -> Int64 {
    let Ok(file) = readFileBytes("shot.wav") else { return 1 }
    let Ok(sound) = Sound.wav(file) else { return 1 }
    let Ok(speakers) = Speakers.open() else { return 1 }
    let mut mixer = Mixer.of()
    let shot = mixer.add(sound)
    mixer.play(shot, volume: 0.8)
    await speakers.finish(mixer)
    return 0
}
```

A mixer makes 48,000 frames a second, each with a sample for the left and one for the right.
What a program asks of it takes effect at the next `speakers.play(mixer)`, or the next
`mixer.take(n)` in a test. The change of a volume takes a few milliseconds, so it does not click.

`playAt` plays a sound at a place, and `listen` says where the head is that hears it. Places are
meters, with `x` to the left, `y` up and `z` ahead, as in `std/graphics/pose`.

If the sum of all sounds is louder than a speaker can play, the mixer turns it down for a
moment. It mixes at most 64 sounds at once, those of the highest priority first and then the
loudest. The others go on unheard and come back when there is room.

## Sound

```vyrn
type Sound = { rate: Int64, left: Array<Float32>, right: Array<Float32> }
```

One or two rows of samples, each from -1 to 1, and how many a second has. An empty `right` means
that both sides hear `left`.

## NotSound

```vyrn
type NotSound = { why: String }
```

Why a file is not read as a sound.

## Sound.mono

```vyrn
fn Sound.mono(rate: Int64, samples: consume Array<Float32>) -> Sound
```

A sound of one row, the same on both sides.

## Sound.wav

```vyrn
fn Sound.wav(file: Array<UInt8>) -> Result<Sound, NotSound>
```

The sound of a WAV file without compression, with samples of 8 to 32 bits in one or two
rows.

## Sound.toWav

```vyrn
fn Sound.toWav(self: Sound) -> Array<UInt8>
```

The sound as a WAV file with samples of 16 bits.

## Sound.duration

```vyrn
fn Sound.duration(self: Sound) -> Duration
```

How long it plays.

## Source

```vyrn
protocol Source { fn rate(self) -> Int64; fn next(modify self) -> Array<Float32> }
```

Sound that is made while it plays, such as a compressed file or a synthesizer.

```vyrn
import { sin } from "std/math"
import { Source } from "std/sound"

type Siren = { at: Int64 }

impl Source for Siren {
    fn rate(self) -> Int64 { return 48000 }

    fn next(modify self) -> Array<Float32> {
        let mut out: Array<Float32> = []
        for _ in 0..512 {
            let v = Float32(sin(Float64(self.at) * 0.06) * 0.3)
            out.push(v)
            out.push(v)
            self.at += 1
        }
        return out
    }
}
```

### `fn rate(self) -> Int64`

Frames in a second.

### `fn next(modify self) -> Array<Float32>`

The next frames, left and right in turn, or none at the end.

## Effect

```vyrn
protocol Effect { fn apply(modify self, left: modify Array<Float32>, right: modify Array<Float32>) -> Unit }
```

Changes what a group plays. It gets 64 frames at a time.

## Clip

```vyrn
type Clip = { mixer: Int64, n: Int64 }
```

A sound that a mixer took in.

## Group

```vyrn
type Group = { mixer: Int64, n: Int64 }
```

Sounds that share a volume, effects and a pause.

## Playing

```vyrn
type Playing = { mixer: Int64, id: Int64 }
```

A sound that plays, or has played.

## Mixer

```vyrn
type Mixer = { changes: Array<Change>, latest: Latest, playing: Map<Int64, Known>, id: Int64, clips: Int64, groups: Array<Bool>, voices: Int64, most: Int64, eared: Bool, solids: Int64, engine: Option<Engine>, number: Int64 }
```

Plays sounds together. The speakers, or `take`, move it on.

### `id: Int64`

Which of the program's mixers it is, from 1.

### `groups: Array<Bool>`

Whether each group is paused.

### `eared: Bool`

Whether the engine has the recordings of ears.

### `solids: Int64`

How many solids the space has.

### `engine: Option<Engine>`

What makes the sound if no other thread does.

### `number: Int64`

The number the speakers know it by, or 0 before they first play it.

## Mixer.of

```vyrn
fn Mixer.of(most: Int64 where value >= 1 = 64) -> Mixer
```

At most `most` sounds are mixed at once.

## Mixer.add

```vyrn
fn Mixer.add(modify self: Mixer, sound: consume Sound) -> Clip
```

Takes a sound in, to play it any number of times. One of another rate than 48,000 is converted
here, so add long ones before the program needs them.

## Mixer.remove

```vyrn
fn Mixer.remove(modify self: Mixer, clip: Clip) -> Unit
```

Gives the memory of a clip back. What still plays of it ends, and nothing plays it again.

## Mixer.group

```vyrn
fn Mixer.group(modify self: Mixer, volume: Float32 = 1) -> Group
```

Makes a group, such as music or voices.

## Mixer.setGroup

```vyrn
fn Mixer.setGroup(modify self: Mixer, group: Group, volume: Float32) -> Unit
```

## Mixer.pause

```vyrn
fn Mixer.pause(modify self: Mixer, group: Group) -> Unit
```

Stops the time of a group. Its sounds go on from there at `resume`.

## Mixer.resume

```vyrn
fn Mixer.resume(modify self: Mixer, group: Group) -> Unit
```

## Mixer.hold

```vyrn
fn Mixer.hold(modify self: Mixer, group: Group, on: Bool) -> Unit
```

## Mixer.addEffect

```vyrn
fn Mixer.addEffect(modify self: Mixer, group: Group, effect: consume any Effect) -> Unit
```

Adds an effect after the others of a group.

## Mixer.play

```vyrn
fn Mixer.play(modify self: Mixer, clip: Clip, volume: Float32 = 1, speed: Float64 = 1, repeat: Bool = false, priority: Int64 = 0, group: Group = everything(..)) -> Playing
```

Plays a clip, as loud as it was made if `volume` is 1. At `speed` 2 it is an octave higher
and takes half the time. If too many sounds play, those of a higher `priority` are heard.

## Mixer.playAt

```vyrn
fn Mixer.playAt(modify self: Mixer, clip: Clip, at: Vec3, volume: Float32 = 1, speed: Float64 = 1, repeat: Bool = false, near: Float32 = 1, far: Float32 = 100, going: Vec3 = [..], priority: Int64 = 0, group: Group = everything(..)) -> Playing
```

Plays a clip at a place in the world, in meters. It is as loud as it was made up to `near` meters
from the listener, about half as loud at twice that, and silent from `far` on. `going` is how
fast it moves, in meters a second: a sound that comes closer is higher.

## Mixer.move

```vyrn
fn Mixer.move(modify self: Mixer, playing: Playing, at: Vec3, going: Vec3 = [..]) -> Unit
```

Moves a sound. Call it once a frame for what moves. A sound without a place, such as a stream,
gets one.

## Mixer.listen

```vyrn
fn Mixer.listen(modify self: Mixer, head: Pose, headphones: Bool = false, going: Vec3 = [..]) -> Unit
```

Says where the listener's head is and where it looks, and how fast it moves. With `headphones`
each sound goes through recordings of real ears, so front, behind, above and below differ.
Without, it goes from one speaker to the other.

## Mixer.goThrough

```vyrn
fn Mixer.goThrough(modify self: Mixer, space: consume Space) -> Unit
```

Sends the sounds that have a place through `space` from now on: around its corners, through its
doors and walls, and back from them as an echo. It takes the place of the space before. The echo
passes the volume of a group and not its effects.

## Mixer.moveSolid

```vyrn
fn Mixer.moveSolid(modify self: Mixer, solid: Solid, at: Pose) -> Unit
```

Moves a solid of the space, such as a door that opens.

## Mixer.start

```vyrn
fn Mixer.start(modify self: Mixer, clip: Clip, volume: Float32, speed: Float64, repeat: Bool, priority: Int64, group: Group, spot: consume Array<Spot>) -> Playing
```

## Mixer.stream

```vyrn
fn Mixer.stream(modify self: Mixer, source: consume any Source, volume: Float32 = 1, priority: Int64 = 1, group: Group = everything(..)) -> Playing
```

Plays what `source` makes, such as the music of a file. It is made a little ahead of what is
heard.

## Mixer.setVolume

```vyrn
fn Mixer.setVolume(modify self: Mixer, playing: Playing, volume: Float32) -> Unit
```

## Mixer.setSpeed

```vyrn
fn Mixer.setSpeed(modify self: Mixer, playing: Playing, speed: Float64) -> Unit
```

Changes how fast and how high a sound plays.

## Mixer.stop

```vyrn
fn Mixer.stop(modify self: Mixer, playing: Playing, fade: Duration = millis(..)) -> Unit
```

Ends a sound, over `fade` so that it does not click.

## Mixer.isPlaying

```vyrn
fn Mixer.isPlaying(self: Mixer, playing: Playing) -> Bool
```

Whether a sound has not ended yet. A sound that is paused, or that nobody hears, has not.

## Mixer.count

```vyrn
fn Mixer.count(self: Mixer) -> Int64
```

How many sounds have not ended yet.

## Mixer.take

```vyrn
fn Mixer.take(modify self: Mixer, n: Int64) -> Array<Float32>
```

The next frames, left and right in turn: `n` of them, or up to 63 more so that they are a
multiple of 64. A test reads what would be heard, with no speakers.

## Mixer.own

```vyrn
fn Mixer.own(modify self: Mixer) -> Engine
```

The mixer's own engine, with all that was asked for. `keep` puts it back.

## Mixer.keep

```vyrn
fn Mixer.keep(modify self: Mixer, engine: consume Engine) -> Unit
```

## Mixer.taken

```vyrn
fn Mixer.taken(self: Mixer, clip: Clip) -> Int64
```

## Mixer.heard

```vyrn
fn Mixer.heard(self: Mixer, playing: Playing) -> Int64
```

## Mixer.known

```vyrn
fn Mixer.known(self: Mixer, group: Group) -> Int64
```
