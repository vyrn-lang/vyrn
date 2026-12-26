# std/redis

Redis and Valkey, over TCP, TLS or a Unix socket.

```vyrn
import { env } from "std/env"
import { Redis, RedisError } from "std/redis"

let cache: Redis = Redis.at(env("REDIS_URL") ?? "redis://localhost")

fn greeting(name: String) -> Result<String, RedisError> {
    if let Some(kept) = await cache.get("greeting:\{name}")? {
        return Ok(kept)
    }
    let made = "Hello, \{name}"
    await cache.set("greeting:\{name}", made, 60)?
    return Ok(made)
}
```

A `Redis` keeps its connections open, so a program makes one and shares it. A
command that waits lets other tasks run, and the commands that several tasks
ask for in the meantime go to the server together, on one connection. One that
may wait at the server, such as `BLPOP`, and one that sends much get a
connection of their own. `pipeline` sends many commands at once and waits once.

## RedisOffline

```vyrn
type RedisOffline = { why: String }
```

The server cannot be reached, or the connection to it ended.

## RedisRefused

```vyrn
type RedisRefused = { why: String }
```

The server refuses the command, in its own words, such as `WRONGTYPE ..`.

## RedisError

```vyrn
type RedisError = RedisOffline | RedisRefused
```

Why a command gave no answer.

## RedisNone

```vyrn
type RedisNone = {  }
```

There is no such value.

## RedisInt

```vyrn
type RedisInt = { value: Int64 }
```

An integer.

## RedisBytes

```vyrn
type RedisBytes = { value: Array<UInt8> }
```

Text or bytes, which Redis does not tell apart.

## RedisList

```vyrn
type RedisList = { items: Array<RedisReply> }
```

A list of answers.

## RedisReply

```vyrn
type RedisReply = RedisNone | RedisInt | RedisBytes | RedisList | RedisRefused
```

What the server answers to one command.

## RedisReply.text

```vyrn
fn RedisReply.text(self: RedisReply) -> Option<String>
```

The answer as text: an integer's digits, and `None` where there is no
value, or a list, a refusal or bytes that are not UTF-8.

## Redis

```vyrn
type Redis = { pool: Int64, lane: Int64 }
```

A Redis server. It is a plain value, so module state, a record and a forked
task may hold it, and each copy means the same connections.

## Redis.at

```vyrn
fn Redis.at(address: String, most: Int64 where value >= 1 = 10, roots: String = "") -> Redis
```

The server at `address`, such as `redis://user:password@host:6379/0`,
with at most `most` connections. It connects when a command needs it, so
a wrong address is the first command's error.

`rediss://` encrypts, and the server's certificate has to name the host
and lead to a public authority or to one of the PEM certificates
`roots`. `redis+unix:///run/redis.sock?db=1` names a Unix socket.

## Redis.command

```vyrn
fn Redis.command(self: Redis, parts: Array<String>) -> Result<RedisReply, RedisError>
```

Runs any command. Each part is one argument, so no value becomes a
second command.

```vyrn
import { Redis, RedisError, RedisReply } from "std/redis"

fn newest(cache: Redis) -> Result<RedisReply, RedisError> {
    return await cache.command(["LRANGE", "news", "0", "9"])
}
```

## Redis.pipeline

```vyrn
fn Redis.pipeline(self: Redis, commands: Array<Array<String>>) -> Result<Array<RedisReply>, RedisError>
```

Runs each of `commands`, sent together, and answers in their order. One
that the server refuses has a `RedisRefused` for its answer.

## Redis.together

```vyrn
fn Redis.together(self: Redis, commands: Array<Array<String>>) -> Result<Array<RedisReply>, RedisError>
```

Runs `commands` as one step: no other client's command runs between
them, and none of them runs where the server cannot read one.

## Redis.get

```vyrn
fn Redis.get(self: Redis, key: String) -> Result<Option<String>, RedisError>
```

The text that `key` holds, or `None`.

## Redis.getBytes

```vyrn
fn Redis.getBytes(self: Redis, key: String) -> Result<Option<Array<UInt8>>, RedisError>
```

The bytes that `key` holds, or `None`.

## Redis.set

```vyrn
fn Redis.set(self: Redis, key: String, value: String, seconds: Int64 where value >= 0 = 0) -> Result<Bool, RedisError>
```

Keeps `value` under `key`, for `seconds` where that is above 0.

## Redis.setBytes

```vyrn
fn Redis.setBytes(self: Redis, key: String, value: consume Array<UInt8>, seconds: Int64 where value >= 0 = 0) -> Result<Bool, RedisError>
```

Keeps the bytes `value` under `key`, for `seconds` where that is above 0.

## Redis.delete

```vyrn
fn Redis.delete(self: Redis, key: String) -> Result<Bool, RedisError>
```

Forgets `key`, and whether it was there.

## Redis.has

```vyrn
fn Redis.has(self: Redis, key: String) -> Result<Bool, RedisError>
```

Whether `key` holds a value.

## Redis.increment

```vyrn
fn Redis.increment(self: Redis, key: String, by: Int64 = 1) -> Result<Int64, RedisError>
```

Adds `by` to the integer that `key` holds, which is 0 where it holds
none, and answers the sum.

## Redis.expire

```vyrn
fn Redis.expire(self: Redis, key: String, seconds: Int64) -> Result<Bool, RedisError>
```

Forgets `key` after `seconds`, and whether it was there.

## Redis.publish

```vyrn
fn Redis.publish(self: Redis, channel: String, text: String) -> Result<Int64, RedisError>
```

Sends `text` to everyone who listens to `channel`, and answers how many
did.

## Redis.count

```vyrn
fn Redis.count(self: Redis, parts: Array<String>) -> Result<Int64, RedisError>
```

Runs a command whose answer is an integer.

## Redis.subscribe

```vyrn
fn Redis.subscribe(self: Redis, channels: Array<String>) -> Result<RedisSubscription, RedisError>
```

Listens to `channels` on a connection of its own.

```vyrn
import { print } from "std/io"
import { Redis, RedisError } from "std/redis"

fn follow(news: Redis) -> Result<Bool, RedisError> {
    let heard = await news.subscribe(["news"])?
    while true {
        let m = await heard.next()?
        print("\{m.channel}: \{m.text}")
    }
    return Ok(true)
}
```

## Redis.close

```vyrn
fn Redis.close(self: Redis) -> Unit
```

Closes the connections that no command uses, and each other one when its
command ends. A command after it is refused.

## RedisMessage

```vyrn
type RedisMessage = { channel: String, text: String }
```

A message that somebody published.

## RedisSubscription

```vyrn
type RedisSubscription = { line: Line }
```

The messages of some channels. Its release ends the subscription.

## RedisSubscription.next

```vyrn
fn RedisSubscription.next(modify self: RedisSubscription) -> Result<RedisMessage, RedisError>
```

Waits for the next message.
