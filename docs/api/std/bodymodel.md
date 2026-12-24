# std/bodymodel

The model of a function body: what a run of its statements does, what must
hold for one to end as its caller asks, and the proof that it then does.

## Step

```vyrn
type Step = enum { Skip, Set(Path, Ex), Edit(Path, How), Forget(Marks, Marks), Suppose(fn(State) -> Prop), Check(fn(State) -> Prop), Seq(Step, Step), Ite(Ex, Step, Step), Loop(Marks, Marks, fn(State) -> Prop, Step), Break, Continue, Ret(Ex) }
```

The statements a body is made of, as the proof about it reads them.
