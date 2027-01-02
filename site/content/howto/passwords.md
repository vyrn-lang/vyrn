---
title: "Passwords, ids and tokens"
description: "Store a password as a hash, create ids, and make random tokens."
group: "Files and network"
order: 3
---

## Store a password {#password}

[passwords](../../guide/passwords.vyrn)

1. `let stored = await hashPassword(` The text to store in the database: the hash, a random salt and the cost settings.
2. `await verifyPassword("correct horse", stored)` Reads the salt and the settings from the stored text.

The hash is Argon2id. Libraries of other languages read the same format.

Hashing takes about 70 ms of one processor core. A server answers other requests meanwhile, and hashes one password at a time, so limit how many logins one address may send.

If no user has the name, call `verifyPassword(typed, "")`. It takes as long as a wrong password and answers `false`.

One hash fills 19 MiB of memory twice, and an attacker with a stolen database has to do that work for each guess. `sha256` is fast to compute and is not suited to passwords.

## Ids and tokens {#tokens}

[tokens](../../guide/tokens.vyrn)

1. `Uuid.random()` Contains no information.
2. `Uuid.ordered()` Starts with the time it was made. New rows go to the end of a database index, and the time can be read from the id.
3. `base64UrlEncode(randomBytes(32))` A token for a session or a link in an email.

The output is different in each run, for example:

```text
6d5b4dcc-9dd0-4b78-ada1-06076b49f3e4
01a2b457-acdd-79ab-b42b-b1d498dcfece
Mhtp_w9v7dqiGZ9J3cxPi6xDCKXFIM3LQpb3Skhf7tU
```

Compare a secret token with `timingSafeEqual` from [std/crypto](/docs/std/crypto.html). The time `==` takes depends on how many leading characters are right. A form needs no hidden token: the server [refuses requests from other sites](/web/server.html#other-sites).
