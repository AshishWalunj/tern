---
name: every-element
description: What the preview has to draw
---

# Every element

A paragraph with **bold**, *italic*, ~~struck out~~, `inline code` and a line that is long enough to wrap when the
editor is as narrow as it is next to a terminal. See [the guide](docs/guide%20one.md), [the web](https://example.com/page),
[a heading below](#fenced-code) or [a file that is gone](docs/gone.md).

## Lists

- One
  - One, nested
    - One, nested twice
- Two

1. First
2. Second
   1. Second, nested

- [x] Done
- [ ] Not done

## Table

| Name | What it is | Count |
| :--- | :---: | ---: |
| `alpha` | The first letter | 1 |
| beta | **The second** letter | 22 |

## Quote

> A quote over
> two lines.
>
> > And one inside it.

## Fenced code

```rust
/// Adds two numbers.
fn add(a: u32, b: u32) -> u32 {
    a + b // the sum
}
```

```ts
export const greet = (name: string): string => `Hello, ${name}`;
```

```nosuchlanguage
whatever { this: is }
```

## Pictures

![A local picture](pictures/blocks.png)

![A picture on the web](http://127.0.0.1:PORT/remote.png) and [![A linked badge](http://127.0.0.1:PORT/badge.svg)](https://example.com/ci)

![A picture by reference][web]

[web]: http://127.0.0.1:PORT/reference.png

## Raw HTML

<p align="center">
  <img src="http://127.0.0.1:PORT/in-html.png" alt="A picture in HTML" width="300">
  <b>Bold from HTML</b>
</p>

<script>document.title = 'this must not run or show';</script>

Press <kbd>⌘K</kbd> in <mark>marked</mark> text. [Runs nothing](javascript:alert(1)).

---

The end.
