---
title: "Passwords, ids and tokens"
description: "Store a password as a hash, create ids, and make random tokens."
group: "Files and network"
order: 3
---

## Store a password {#password}

[passwords](../../guide/passwords.vyrn)

`hashPassword` returns the text to store in the database. It contains the hash, a random salt and the cost settings, and `verifyPassword` reads all three from it. The hash is Argon2id, whose text format is read by the libraries of other languages.

One hash fills 19 MiB of memory twice. An attacker with a stolen database has to do the same work for each guess. `sha256` is fast to compute and is not suited to passwords.

## Ids and tokens {#tokens}

[tokens](../../guide/tokens.vyrn)

The output is different in each run, for example:

```text
6d5b4dcc-9dd0-4b78-ada1-06076b49f3e4
01a2b457-acdd-79ab-b42b-b1d498dcfece
Mhtp_w9v7dqiGZ9J3cxPi6xDCKXFIM3LQpb3Skhf7tU
```

- `Uuid.random()` contains no information.
- `Uuid.ordered()` starts with the time it was made. Rows with these ids are added at the end of a database index. The time can be read from the id.
- 32 random bytes in base64 are a token for a session or a link in an email.

If a server compares a secret token with one from a request, use `timingSafeEqual` from [std/crypto](/docs/std/crypto.html). The time `==` takes depends on how many leading characters are right. For a hidden token in a form, see [std/csrf](/docs/std/csrf.html).
