# Pixel Fruit Shop

A tiny online greengrocer for fruit made of pixels. Plain HTML, CSS and ES modules, with no dependencies and no build step.

```sh
npm start   # http://localhost:8080 (set PORT to change it)
npm test
```

| File | What is in it |
| --- | --- |
| `data/fruits.json` | The catalogue: prices in pence, stock and descriptions |
| `src/cart.js` | Basket rules as pure functions, including stock limits and delivery |
| `src/app.js` | Renders the page and handles clicks |
| `src/sprites.js` | 16x16 fruit sprites, one character per pixel |
| `tests/cart.test.js` | Tests for the basket rules |

Checkout is pretend. Nothing is charged, sent or stored.
