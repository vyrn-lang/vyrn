---
title: "Redis and S3"
description: "Keep short-lived values in Redis, send messages between programs, and store files in S3."
group: "Other systems"
order: 2
---

## Keep a value for a while {#cache}

`std/database/redis` talks to Redis and Valkey. This function stores its result for a minute:

[cache](../../guide/cache.vyrn)

1. `Redis.at(` One value for the whole program. It connects when the first command needs it.
2. `cache.get(` Returns `None` if the key does not exist or has expired.
3. `Duration.minutes(1)` Redis deletes the value after a minute.

Common commands have a method:

| Method | Effect |
| --- | --- |
| `get` `set` `delete` `has` | read, write, remove or test a key |
| `increment` | adds to a number and returns the sum |
| `expire` | deletes a key after some time |
| `command(["LRANGE", "news", "0", "9"])` | runs any other command |

## Several commands at once {#pipeline}

| Method | Use |
| --- | --- |
| `pipeline(commands)` | send many commands and wait once |
| `together(commands)` | the same, and no command of another program runs in between |

If several [tasks](/guide/tasks.html) use Redis at the same time, their commands are sent together.

## Messages between programs {#publish}

`publish("news", text)` sends a text to all programs that listen to the channel `news`. This function listens:

[news](../../guide/news.vyrn)

1. `subscribe(["news"])` Opens a connection for this subscription.
2. `news.next()` Waits for the next message.

Redis does not keep a message. A program that connects later does not receive it.

## Store files in S3 {#s3}

`std/s3` stores files in Amazon S3, and in other services with the same protocol, such as Cloudflare R2 or MinIO:

[store](../../guide/store.vyrn)

1. `photos.put(` Uploads the file `name`, and replaces one that exists.
2. `photos.link(name` An address that works for an hour. Anyone who has it can read the file.
3. `S3Keys {` The access key, from the environment.
4. `"eu-central-1"` The region of the bucket.

For another service, add its address: `S3.at("photos", keys, "auto", "https://ACCOUNT.r2.cloudflarestorage.com")`.

| Method | Effect |
| --- | --- |
| `get` `getBytes` | the content of a file, or `None` |
| `info` | its size and the time of its last change |
| `list("2027/")` | up to 1,000 files whose names start with this text |
| `delete` | removes a file |

A file is held in memory while it is sent or received.
