kind: pr
head: profile-servers
title: feat(profile): vyrn serve and vyrn dev are profiled while they run

`vyrn serve --profile=time app.vyrn` (or `--profile` for counts) measures the server, and `vyrn profile app.vyrn` in another terminal reports every request so far. `vyrn dev` takes the same flags and starts a new profile at each build.

- The server saves its profile after an answer, then rests 19 times as long as the save took, so saving costs at most a twentieth of its time.
- The time between two calls into the program is in no row, so an idle server shows no time.
- `live` is what the program holds now, so a row that grows with the requests is a leak.
- `vyrn dev` measures the server only. The browser client is built without counters.
- `--workers` is refused beside a profile, because a profile measures one instance.
- `--profile` may now follow the file for every command but `run`, which hands its later flags to the program.

Numbers, on a `handle` of 2 ms (median of 1,000 requests, best of 3, 4 cores): sampling adds 0.07 ms per request and counting 2.7 ms. The sampled total was 98% of the time spent in the guest.

Tests: 2,178 pass on Linux. Removing the idle-time rule or the plain client build fails its own test. Not run here: Windows and macOS.
