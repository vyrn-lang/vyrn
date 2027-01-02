# std/password

Password storage: a slow, salted hash that a stolen database does not give
away.

```vyrn
import { hashPassword, verifyPassword } from "std/password"

fn main() -> Int64 {
    let stored = await hashPassword("correct horse")
    return if await verifyPassword("correct horse", stored) { 0 } else { 1 }
}
```

The hash is Argon2id (RFC 9106), written as the `$argon2id$..` text other
libraries read and write. It names its own cost and salt, so a program that
raises the cost still verifies the passwords it stored before.

Hashing waits, so a server answers other requests meanwhile. The hashes of a program
run one after another: limit how many logins one address may send.

## HashMemory

```vyrn
type HashMemory = Int64 where 8 <= value && value <= 1048576
```

The memory a hash fills, in KiB: at most 1 GiB.

## HashPasses

```vyrn
type HashPasses = Int64 where 1 <= value && value <= 524288
```

How often a hash fills its memory.

## HashCost

```vyrn
type HashCost = { memory: HashMemory, passes: HashPasses }
```

The work one hash takes, for the server and for each guess of an attacker. It fills
at most 4 GiB in all, which is libsodium's "sensitive" cost and takes seconds.

## hashCost

```vyrn
fn hashCost() -> HashCost
```

The cost `hashPassword` uses: 19 MiB filled twice, the least OWASP advises.

## hashPassword

```vyrn
fn hashPassword(password: String) -> String
```

The text to store for `password`. Each call draws a new salt, so two users
with one password have different texts.

## hashPasswordAt

```vyrn
fn hashPasswordAt(password: String, cost: HashCost) -> String
```

`hashPassword` at another cost.

## verifyPassword

```vyrn
fn verifyPassword(password: String, stored: String) -> Bool
```

Whether `password` is the one `stored` was made from, at the cost `stored`
names. If `stored` is not an Argon2id hash, no password matches it, and the answer
takes as long as one at `hashCost()`. So a login that has no `stored` for a name
passes "", and its time does not tell that the name is unknown.

## needsRehash

```vyrn
fn needsRehash(stored: String, cost: HashCost) -> Bool
```

Whether `stored` took less memory or fewer passes than `cost`, or is not an Argon2id
hash. A program that raises its cost asks this after a successful
login, when it holds the password, and stores a new hash.
