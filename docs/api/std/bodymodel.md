# std/bodymodel

The model of a function body: what a run of its statements does, what must
hold for one to end as its caller asks, and the proof that it then does.

## Skip

```vyrn
type Skip = {  }
```

## Set

```vyrn
type Set = { at: Path, value: Ex }
```

## Edit

```vyrn
type Edit = { at: Path, how: How }
```

## Forget

```vyrn
type Forget = { words: Marks, arrays: Marks }
```

## Suppose

```vyrn
type Suppose = { value: fn(State) -> Prop }
```

## Check

```vyrn
type Check = { value: fn(State) -> Prop }
```

## Seq

```vyrn
type Seq = { first: Step, next: Step }
```

## Ite

```vyrn
type Ite = { test: Ex, then: Step, other: Step }
```

## Loop

```vyrn
type Loop = { words: Marks, arrays: Marks, keeps: fn(State) -> Prop, body: Step }
```

## Break

```vyrn
type Break = {  }
```

## Continue

```vyrn
type Continue = {  }
```

## Ret

```vyrn
type Ret = { value: Ex }
```

## Step

```vyrn
type Step = Skip | Set | Edit | Forget | Suppose | Check | Seq | Ite | Loop | Break | Continue | Ret
```

The statements a body is made of, as the proof about it reads them.
