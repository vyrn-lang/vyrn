# std/metrics

Numbers a running program keeps about itself, in the text form Prometheus
and the tools that read its format collect.

```vyrn
import { Request, Response } from "std/message"
import { countOne, metricsPage } from "std/metrics"

fn handle(req: Request) -> Response {
    if req.path == "/metrics" {
        return metricsPage()
    }
    countOne("page_views_total", ["page": "home"])
    return Response.text(200, "text/plain", "hello")
}
```

A metric starts at its first use, and its name has one kind from then on.
Each set of labels is a series of its own that stays until the program
ends, so a label takes few values: a route, not a user's id.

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

## describeMetric

```vyrn
fn describeMetric(name: MetricName, help: String) -> Unit
```

Says what metric `name` means, for whoever reads it.

## countOne

```vyrn
fn countOne(name: MetricName, labels: Labels) -> Unit
```

Adds 1 to the counter `name`.

## countBy

```vyrn
fn countBy(name: MetricName, labels: Labels, n: Float64) -> Unit
```

Adds `n` to the counter `name`, which only grows: an `n` below
0 traps.

## setGauge

```vyrn
fn setGauge(name: MetricName, labels: Labels, v: Float64) -> Unit
```

Sets the gauge `name`, a number that goes up and down, to `v`.

## observe

```vyrn
fn observe(name: MetricName, labels: Labels, v: Float64) -> Unit
```

Adds the observation `v`, a time in seconds, to the histogram `name`. Its
buckets reach from 5 milliseconds to 10 seconds.

## metricsText

```vyrn
fn metricsText() -> String
```

Every metric in the text form, in the order of first use.

## metricsPage

```vyrn
fn metricsPage() -> Response
```

The answer to a request for the metrics: those of the server, then the
program's own.
