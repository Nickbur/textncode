<p align="center">
  <img src="harbor.svg" width="360" alt="Two boats in the harbour">
</p>

# Berths

Six berths, the deepest one by the pier. Depths are measured at **low water**
and checked by the diver *every spring*. The numbers come from
[the tide table](../src/tide.rs) and the [notes](../notes/todo.md).

| Berth | Depth | Longest boat | Power |
| ----- | ----: | -----------: | ----- |
| Pier  | 4.8 m |         32 m | 63 A  |
| North | 3.1 m |         18 m | 32 A  |
| Slip  | 1.2 m |          7 m | none  |

## Before the season

- [x] Replace the fenders at the pier
- [x] Dredge the north berth
- [ ] Renew the power post at the slip
  - the old one trips when it rains
  - ask Oksana for the drawings

> A boat that draws more than the berth at low water waits for the tide. The
> office tells the skipper the hour.

## Asking for a berth

```ts
const free = await berths.find({ draught: 2.4, on: "2026-12-20" });
if (free.length === 0) {
    // Nothing until the tide comes in.
    await queue.add(skipper, { until: tide.next("high") });
}
```

1. Send the length and the draught with `harbor ask`.
2. Wait for the answer, it takes a minute.
3. Come in on channel `12`.

---

See [Before the season](#before-the-season) for what is still to do, or the
[port office](https://example.com/port).
