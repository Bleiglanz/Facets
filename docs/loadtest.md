# Load test

Measured on 2026-12-11 with `scripts/loadtest.sh` (the tool is `tools/loadtest`). It replaces
the capacity estimates of the earlier parts with measurements and decides items 5 and 6 of
`implementation4.md`. The complete output of the run, with every request class of every
step, is written to `target/loadtest/results.md`; this file holds the headline numbers and
what follows from them. The load test never fails the build.

## Machine

- 11th Gen Intel(R) Core(TM) i7-1165G7 @ 2.80GHz, 8 hardware threads, 31 GB memory, Linux 7.0.0-114044-tuxedo
- PostgreSQL 18.7 (Ubuntu 18.7-1.pgdg24.04+5)
- Server, PostgreSQL and the load generator ran on this one machine.
- The server ran as a release build with its defaults: a pool of 20 connections to
  PostgreSQL and 5 s of waiting for one before a request is answered with 503.

## Data and scenario

Created by the tool through the application: one user per simulated user (2,000), 20 spaces,
50 channels (one of them read by every user), one table with 100,000 rows and ten columns
with 2 % of its rows restricted to a single user, one dashboard document with ten embedded
charts on that table, 5,000 documents and 20,000 tickets.

Each simulated user signs in, holds one event stream and loops with a think time of 5 to 15
seconds: open pages (40 %), read and post in channels (25 %), edit table cells (15 %), open
the dashboard with its ten charts (5 %), type in a shared document over the WebSocket (10 %),
search (5 %). Like a browser, a user who receives an event for something they are looking at
fetches it again: a message of a channel, a row of the table. One further client posts into
the large channel once per second. Each step is five minutes after a warm-up of 30 seconds.

## Numbers per step

| Users | Requests/s | Errors | Page p95 | Cell edit p95 | Search p95 | Event arrival p95 | Message visible p95 | Pool wait p95 | PG active avg / max | PG waiting max | Server CPU avg | Server memory max |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 100 | 128 | 8.49 % | 5.64 s | 4.92 s | 5.26 s | 4.80 s | 8.26 s | 5.00 s | 15.4 / 19 | 0 | 14 % | 197 MB |
| 250 | 254 | 74.92 % | 6.21 s | 5.04 s | 5.39 s | 5.09 s | 10.03 s | 5.02 s | 17.4 / 19 | 0 | 15 % | 626 MB |
| 500 | 402 | 92.02 % | 6.15 s | 5.06 s | 5.41 s | 5.12 s | 10.13 s | 5.03 s | 17.9 / 19 | 0 | 18 % | 922 MB |
| 1000 | 576 | 96.11 % | 6.08 s | 5.06 s | 5.38 s | 5.15 s | 10.22 s | 5.05 s | 18.0 / 19 | 0 | 31 % | 1070 MB |
| 2000 | 747 | 97.30 % | 6.14 s | 5.08 s | 5.41 s | 5.23 s | 10.63 s | 5.05 s | 17.3 / 19 | 0 | 59 % | 1244 MB |

"Event arrival" is the time from a write to its event on the streams of other users.
"Message visible" is the time from posting into the large channel until a subscriber has
fetched the message after its event. "Errors" are responses other than success, almost all
of them 503 after 5 s of waiting for a database connection.

## The first limit, and its cause

**The limit is reached below 100 concurrent users, and it is PostgreSQL's processor time on
this machine.** At 100 users the database processes used 6.4 of the 8 hardware threads on
average, the pool of 20 connections was in use throughout (15.4 statements active on
average, 19 at most), and a request waited 2.1 s for a connection at the median and the full
5 s at the 95th percentile. Nothing waited on a lock, the server process itself used 14 % of
one core and 197 MB, and no event was lost. Every step above 100 users shows the same state
with more of the requests refused; those rows say that the system is saturated, not how it
behaves with that many users.

Two kinds of request used the database time:

1. **Fetching again after an event.** One message per second in a channel with 100 readers
   made 31,516 message fetches in the step, about 100 per second. A fetch takes about 70 ms
   of database time when the system is idle, so this alone asked for about 7 connections all
   the time. This is the refetch storm of item 6.
2. **Charts over the large table.** A chart aggregates the 100,000 rows under row level
   security, which decides for each row whether the caller may see it: 0.3 to 0.7 s per
   chart when idle, ten charts per dashboard, 2,002 chart requests in the step. Of the slow
   statements in the server's log, about seven in eight were chart aggregates. The first
   page of the table itself (count and sort of the 100,000 rows) takes about 1.2 s when idle.

One defect was found and corrected while trying the tool, before this run: the sidebar's
query for "has this page something inside" read every object for every sibling (3 s per page
with this data set, 20 ms after the correction).

What this means for capacity: with tables of this size and a dashboard that every twentieth
action opens, this machine serves fewer than 100 active users. The server process is not the
limit; the database is, and within it the cost of deciding visibility row by row in
aggregates. That cost is not addressed by part 4.

### The step at 100 users in detail

Measured for 310 s. Streams open at the end: 100 of 100; streams that ended and were reopened: 0; stream requests refused or failed: 0; sign-ins refused so far: 0.

| Request class | Count | Errors | p50 | p95 | p99 |
|---|---:|---:|---:|---:|---:|
| cell edit | 349 | 3 | 2.42 s | 4.92 s | 5.02 s |
| channel | 524 | 8 | 3.28 s | 6.03 s | 6.47 s |
| chart | 2002 | 67 | 3.93 s | 7.47 s | 8.80 s |
| dashboard | 103 | 18 | 13.52 s | 18.38 s | 18.94 s |
| editor open | 236 | 18 | 6.04 s | 11.30 s | 12.37 s |
| message refetch | 31516 | 3074 | 2.13 s | 5.01 s | 5.02 s |
| page | 901 | 15 | 3.21 s | 5.64 s | 6.20 s |
| post | 157 | 5 | 2.23 s | 4.94 s | 5.09 s |
| post (large channel) | 312 | 5 | 2.53 s | 4.92 s | 5.01 s |
| row refetch | 3470 | 170 | 1.94 s | 5.00 s | 5.01 s |
| search | 99 | 1 | 2.89 s | 5.26 s | 5.50 s |
| table data | 170 | 0 | 4.82 s | 11.15 s | 13.08 s |

| Measure | Value |
|---|---:|
| Write to arrival on other streams, p50 / p95 / p99 (34433 arrivals) | 2.51 s / 4.80 s / 5.00 s |
| Post to visible after refetch, p50 / p95 / p99 (28307 fetches) | 4.52 s / 8.26 s / 9.04 s |
| Pool wait, p50 / p95 / p99 / max | 2.10 s / 5.00 s / 5.01 s / 5.02 s |
| PostgreSQL sessions of the application: active avg / max, waiting on a lock max, open max | 15.4 / 19, 0, 20 |
| Server process: CPU avg / max (100 % is one core), memory max | 14 % / 36 %, 197 MB |
| PostgreSQL processes: CPU avg / max | 639 % / 777 % |
| Load generator: CPU avg / max | 4 % / 8 % |
| Large-channel events: expected on connected streams, lost | 29800, 0 |

## Fault run

250 users; the server's listening connection to PostgreSQL was terminated 10 times. Large-channel events expected on streams that were connected: 55250. **Never arrived: 9250.**

| Users | Requests/s | Errors | Page p95 | Cell edit p95 | Search p95 | Event arrival p95 | Message visible p95 | Pool wait p95 | PG active avg / max | PG waiting max | Server CPU avg | Server memory max |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 250 | 216 | 73.27 % | 6.02 s | 5.03 s | 5.32 s | 5.05 s | 10.00 s | 5.01 s | 17.9 / 20 | 0 | 14 % | 1257 MB |

Without terminations no event was lost in any step (0 of 29,800 at 100 users, 0 of 53,202
at 250), although the system was saturated in the same way. The 9,250 events of the fault
run are therefore events that were sent while the listening connection was being
re-established: about 925 for each of the ten terminations, which is 250 streams times the
three to four seconds until the server listens again. The pages concerned stay stale until
the next event for the same thing.

## The two decisions

| Finding | Number | Consequence |
|---|---|---|
| The fault run loses any event | 9,250 of 55,250 events never arrived | **Item 5 (event catch-up) is built** |
| At 500 users or fewer, message visibility p95 exceeds 1 s | 8.26 s at 100 users, 10.03 s at 250, 10.13 s at 500 | **Item 6 (refetch storms) is built** |
| Posting into the large channel pushes page p95 above 1 s | page p95 5.64 s at 100 users; the large channel is one of two causes, see above | (already decided by the line above) |

## After items 5 and 6

Both items were built, and the steps that decided them were run again on the same machine
and the same seeded database (which by then also held the messages of the first run). The
simulated page was changed with the application: it sends the id of the last event when its
stream comes back, collects the messages its events name for 150 ms plus up to 200 ms and
asks for them in one request, fetches the newest page on `resync`, and tries a fetch again
that the server did not answer (after one, two and four seconds).

### The large-channel step (item 6)

| | Requests/s | Errors | Page p95 | Event arrival p95 | Message visible p95 | Pool wait p95 | Message fetches | of them failed | Message fetch p50 / p95 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 100 users, before | 128 | 8.49 % | 5.64 s | 4.80 s | 8.26 s | 5.00 s | 31,516 | 3,074 | 2.13 s / 5.01 s |
| 100 users, after | 115 | 1.31 % | 4.91 s | 4.12 s | 8.12 s | 4.28 s | 28,570 | 380 | 1.28 s / 4.30 s |
| 250 users, before | 254 | 74.92 % | 6.21 s | 5.09 s | 10.03 s | 5.02 s | | | |
| 250 users, after | 225 | 66.32 % | 6.04 s | 5.08 s | 10.32 s | 5.01 s | 51,649 | 37,051 | 5.00 s / 5.01 s |
| 50 users, after | 60 | 0.00 % | 1.13 s | 278 ms | 662 ms | 122 ms | 15,515 | 0 | 3.4 ms / 134 ms |

**Item 6 does not lift the limit this test found.** At 100 users fewer requests fail and a
message fetch is answered sooner, but a message still takes 8 s at the 95th percentile to
be visible, and the machine is saturated as before. The reasons:

- The large channel receives one message per second. Collecting for 150 to 350 ms merges
  the events of a burst; messages that are a second apart are still one request per reader
  and message. The number of fetches fell by a tenth, not by a factor. Collecting helps
  where several things happen at once (a bulk edit, several people answering in the same
  moment); the end-to-end test shows five messages posted together arriving through one
  request.
- The jitter spreads the 100 requests of one message over 200 ms. That flattens the peak
  and does not reduce the work.
- The shared rendering saves the server's processor, which was at 14 % of one core before.
  The time goes into the database: the rights of each request are still checked there, as
  the rule demands.
- The other half of the load, charts that aggregate 100,000 rows under row level security,
  is untouched by part 4.

There is no measurement of 50 users from before the change, so the last line of the table
has nothing to be compared with. It shows where this machine is not saturated: with 50
users every request is answered, and a message is visible within 662 ms at the 95th
percentile. The limit of this machine with this scenario lies between 50 and 100 users,
and what sets it is database time for charts and for message fetches, one per reader and
message.

### The fault run (item 5)

| | Terminations | Events expected | Never arrived | Streams told to fetch again | Fetches after that, failed |
|---|---:|---:|---:|---:|---:|
| 250 users, before | 10 | 55,250 | 9,250 | (did not exist) | |
| 250 users, after, without retries | 10 | 52,500 | 9,206 | 2,250 | 3,802 of 4,500 |
| 50 users, after | 10 | 15,000 | **0** | 500 | 0 of 1,000 |

With 50 users the listening connection was terminated ten times and no event was lost:
each time every stream was told to fetch again (500 notices for 50 streams), every fetch
was answered, and the messages posted while the server was not listening were on the
pages a few seconds later (event arrival p95 1.82 s, message visible p95 3.29 s in that
run, against 278 ms and 662 ms without terminations).

With 250 users the mechanism worked in the same way, 2,250 notices for 250 streams, but
the machine was saturated and refused 3,802 of the 4,500 fetches that followed, so 9,206
messages still did not reach their pages. Catching up cannot deliver what the server is
too busy to answer. That run was made before the page tried such a fetch again; the
retries (one, two and four seconds, in the browser and in the simulated page) were added
because of it, and the 250-user fault run was not repeated with them, since at 250 users
two requests in three fail whatever is asked.

In the 250-user run the streams received nine notices each, not ten (2,250, not 2,500);
in the 50-user run ten each. Why one termination of the saturated run brought no notice
was not investigated; the tool may have terminated a connection that was not yet listening
again.

## Running it

```
scripts/dev-db.sh                 # PostgreSQL 18 for development
scripts/loadtest.sh               # all steps and the fault run, about 50 minutes
LOAD_STEPS=100,250 LOAD_SECS=120 scripts/loadtest.sh
```

`LOAD_STEPS` (user counts, separated by commas), `LOAD_SECS` (measured seconds per step), `LOAD_WARMUP`,
`LOAD_USERS` (users to create), `LOAD_FAULT_USERS` (0 leaves the fault run out), `LOAD_DB`,
`LOAD_OUT`, `LOAD_PORT` and `LOAD_KEEP=1` (keep the database for another run) change the run.
The script creates a database of its own and drops it at the end.
