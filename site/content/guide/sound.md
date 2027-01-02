---
title: "Sound"
description: "Play sounds and music, change their volume and speed, and make sound of your own."
group: "Other systems"
order: 8
---

## Play a sound {#play}

This program plays a bell:

[sound](../../guide/sound.vyrn)

1. `Sound.mono(48000, samples)` A sound from numbers between -1 and 1, of which a second has 48,000.
2. `Speakers.open()` The speakers of the system. They close when `speakers` goes out of scope.
3. `mixer.add(` Takes the sound in once. After that you can play it many times.
4. `mixer.play(` Starts it. It can start again before the first one ends.
5. `await speakers.finish(mixer)` Waits until the sound was heard, because the program ends after it.

`Sound.wav` reads a WAV file:

```vyrn
let Ok(file) = readFileBytes("shot.wav") else { return 1 }
let Ok(shot) = Sound.wav(file) else { return 1 }
```

The program needs SDL 3 on the machine where it runs. A build does not need it. If it is missing, `Speakers.open` returns the error `NoSoundLibrary`.

## In a game or an app {#frames}

Call `speakers.play(mixer)` once in each frame:

```vyrn
while running {
    if fired {
        mixer.play(shot, volume: 0.8)
    }
    speakers.play(mixer)
    // draw the frame
}
```

It hands what you asked for to another thread, which makes the sound. So a frame that takes long does not stop the sound.

## Change what plays {#change}

`mixer.play` returns the sound that plays:

```vyrn
let engine = mixer.play(motor, repeat: true)
mixer.setSpeed(engine, 1.5)
mixer.setVolume(engine, 0.4)
mixer.stop(engine, fade: Duration.millis(300))
```

At a speed of 2 the sound is one octave higher and takes half the time. These changes take a few milliseconds, so you hear no click.

A mixer plays at most 64 sounds at once. If there are more, it chooses by `priority`, and then by how loud they are:

```vyrn
mixer.play(voice, priority: 10)
```

## Sounds at a place {#places}

A sound can come from a place in the world, in meters:

```vyrn
let bird = mixer.playAt(song, [3.0, 2.0, 5.0], repeat: true, near: 2.0, far: 60.0)
```

Up to 2 meters away it is as loud as it was made. At twice that it is about half as loud, and from 60 meters on it is silent.

Say where the listener is in each frame, and move what moves:

```vyrn
mixer.listen(camera, headphones: true)
mixer.move(car, place, going: speed)
```

`camera` is a `Pose`, which is a place and a turn. In it x is left, y is up and z is ahead.

`speed` is in meters a second along each axis. It makes a car that comes closer sound higher.

With `headphones: true` each sound goes through recordings of real ears, so you hear if it is ahead, behind, above or below. They add about 100 KB to the program. Without headphones a sound only goes from the left to the right speaker.

Where the sound is not mixed on a thread of its own, the head is a simple ball, because the recordings take too long there.

## Rooms, walls and doors {#rooms}

A program lists what stands in its world, and the mixer finds out how each sound reaches the listener:

```vyrn
import { Box } from "std/geometry"
import { Turn, pose } from "std/graphics/pose"
import { Mixer } from "std/sound"
import { SoundMaterial, Solid, Space } from "std/sound/space"

fn enter(mixer: modify Mixer) -> Solid {
    let mut space = Space.of()
    space.add(Box { low: [-5.0, -0.2, 0.0], high: [5.0, 0.0, 8.0] }, SoundMaterial.wood())
    space.add(Box { low: [-5.0, 0.0, 8.0], high: [0.0, 3.0, 8.2] }, SoundMaterial.brick())
    let door = space.add(
        Box { low: [0.0, 0.0, 0.0], high: [1.0, 2.1, 0.05] },
        SoundMaterial.wood(),
        pose([0.0, 0.0, 8.0]),
    )
    mixer.goThrough(space)
    return door
}
```

The mixer sends rays from the listener's head 20 times a second. They find the ways around corners and through doors, what comes through the walls, and how long the place echoes. You describe no room and set no echo.

Move a solid to open a door. Its box turns around its own zero, which is the hinge here:

```vyrn
mixer.moveSolid(door, pose([0.0, 0.0, 8.0], Turn.around([0.0, 1.0, 0.0], 90.0)))
```

A solid is a box, a ball, a capsule or a triangle of `std/geometry`. Simple shapes are enough: use one box for a wall, and leave out chairs and cups.

A material says what share of low, middle and high tones it takes at each bounce, and what share comes through:

```vyrn
let glass = SoundMaterial { soak: [0.25, 0.1, 0.03], pass: [0.003, 0.001, 0.0005] }
```

The rays run on a thread of their own. In a web page they run in the worker that mixes.

## Groups {#groups}

A group holds sounds that change together:

```vyrn
let music = mixer.group(volume: 0.5)
mixer.play(song, group: music, repeat: true)
mixer.pause(music)
mixer.resume(music)
mixer.setGroup(music, 0.2)
```

## Music from a file {#music}

`openMusic` opens an Ogg Vorbis, MP3, FLAC or WAV file. All but WAV are decoded while they play, so a long song takes little memory beyond its file:

```vyrn
import { openMusic, readSound } from "std/sound/sound-files"

let Ok(file) = readFileBytes("music.ogg") else { return 1 }
let Ok(song) = openMusic(file, again: true) else { return 1 }
let playing = mixer.stream(song, volume: 0.5, group: music)
```

With `again: true` the song starts anew at its end.

A short sound is decoded once and then played as a clip:

```vyrn
let Ok(steps) = readFileBytes("steps.mp3") else { return 1 }
let Ok(sound) = readSound(steps) else { return 1 }
let step = mixer.add(sound)
```

`std/sound/sound-files` brings a reader for every format. If a program needs only one, it is smaller with the module of that format, such as `std/sound/vorbis`.

## Effects and sound of your own {#own}

An effect changes what a group plays. This one makes it quieter on the right:

```vyrn
type ToLeft = {}

impl Effect for ToLeft {
    fn apply(modify self, left: modify Array<Float32>, right: modify Array<Float32>) {
        for i in 0..right.length {
            right[i] = right[i] * 0.3
        }
    }
}

mixer.addEffect(music, ToLeft {})
```

A `Source` makes its sound while it plays, such as a synthesizer. `mixer.stream(source)` plays it. The page of [std/sound](/docs/std/sound.html) has an example. [Rocks](https://github.com/vyrn-lang/vyrn/tree/main/examples/rocks) makes all its sounds and its music from numbers.

## Record from a microphone {#record}

This program records for three seconds and writes a WAV file:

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

1. `await Microphone.open()` A browser asks the user first, and the program waits for the answer. If the user refuses, it is the error `NoMicrophone`.
2. `microphone.take()` Returns the samples since the last call, 48,000 a second. It keeps the last ten seconds, so call it more often for a longer recording.

A browser can remove what the speakers play from the recording. A native program hears it too, so use headphones for a voice chat.

## Test without speakers {#test}

`mixer.take(n)` returns the next `n` frames instead of playing them, left and right in turn:

```vyrn
test "a shot is heard" {
    let mut mixer = Mixer.of()
    mixer.play(mixer.add(bell(880.0)))
    assert(mixer.take(480).any(x -> x > 0.1))
}
```

## In a web page {#web}

The same program plays in a [web page](/guide/webassembly.html). Serve these files beside `wasi-min.js`:

- `vyrn-sound.js` for a program that plays sound
- `vyrn-microphone.js` for one that records

A browser plays nothing before the user's first click or key, and the sounds wait for it.
