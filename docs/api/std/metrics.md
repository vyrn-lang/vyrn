# std/metrics

Numbers a running program keeps about itself, in the text form Prometheus
and the tools that read its format collect.

```vyrn
import { Request, Response } from "std/http"
import { Counter, metricsPage } from "std/metrics"

let views = Counter.of("page_views_total", "Pages shown")

fn handle(req: Request) -> Response {
    if req.path == "/metrics" {
        return metricsPage()
    }
    views.add(1.0, ["page": "home"])
    return Response.text(200, "text/plain", "hello")
}
```

A metric is declared once, by a `let` of a module, and shown from its first
number on. A second declaration of a name is the same metric if it says the
same, and otherwise traps. A name that the page already has traps too: a
histogram `wait` writes `wait_count`, and the server `http_requests_total`.

Each set of labels is a series of its own that stays until the program ends,
so a label takes few values: a route, not a user's id. A metric keeps its
first 2,000 series, each with at most 4,096 bytes of labels, and the rest
count together as one with the label `overflow="true"`.

## MetricName

```vyrn
type MetricName = String where value =~ "[a-zA-Z_:][a-zA-Z0-9_:]*"
```

The name of a metric: letters, digits, `_` and `:`, with no digit first.
By custom it ends in its unit, and a counter's in `_total`.

## Labels

```vyrn
type Labels = Map<String, String>
```

The labels of a series, by name.

## Counter

```vyrn
type Counter = { at: Int64 }
```

A number that only grows, such as the requests answered.

## Counter.of

```vyrn
fn Counter.of(name: MetricName, help: String) -> Counter
```

The counter `name`; `help` says what it counts.

## Counter.add

```vyrn
fn Counter.add(self: Counter, n: Float64 = 1, labels: Labels = [..:..]) -> Unit
```

Adds `n` to the series with `labels`. An `n` below 0 traps.

## Gauge

```vyrn
type Gauge = { at: Int64 }
```

A number that goes up and down, such as the length of a queue.

## Gauge.of

```vyrn
fn Gauge.of(name: MetricName, help: String) -> Gauge
```

The gauge `name`; `help` says what it measures.

## Gauge.set

```vyrn
fn Gauge.set(self: Gauge, v: Float64, labels: Labels = [..:..]) -> Unit
```

Makes the series with `labels` be `v`.

## Gauge.add

```vyrn
fn Gauge.add(self: Gauge, n: Float64, labels: Labels = [..:..]) -> Unit
```

Adds `n`, which may be below 0, to the series with `labels`.

## Histogram

```vyrn
type Histogram = { at: Int64 }
```

How many observations fell in each range of values, such as the times or
the sizes of answers.

## Histogram.of

```vyrn
fn Histogram.of(name: MetricName, help: String, bounds: Array<Float64> = [..]) -> Histogram
```

The histogram `name`; `help` says what it observes. `bounds` holds the
upper bound of each bucket, finite and in rising order; one more bucket takes
what lies above the last. Left out, they suit a time in seconds, from 5 milliseconds
to 10 seconds, as Prometheus's own clients choose them.

## Histogram.observe

```vyrn
fn Histogram.observe(self: Histogram, v: Float64, labels: Labels = [..:..]) -> Unit
```

Adds the observation `v` to the series with `labels`. NaN lies above each bound.

## metricsText

```vyrn
fn metricsText() -> String
```

Every metric that has a number in the text form, in the order of declaration.

## metricsPage

```vyrn
fn metricsPage() -> Response
```

The answer to a request for the metrics: those of the server, then the
program's own.

Under `vyrn serve --workers` each worker counts its own requests, and the
page shows those of the worker that answers it.
