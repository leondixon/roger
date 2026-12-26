import { test } from 'node:test';
import assert from 'node:assert/strict';
import { add, count, discountFor, remove, setQuantity, totals } from '../src/cart.js';

const apple = { id: 'apple', price: 45, stock: 5 };
const melon = { id: 'melon', price: 500, stock: 10 };
const pear = { id: 'pear', price: 50, stock: 0 };
const fruits = [apple, melon, pear];

test('add puts fruit in the basket without changing the old one', () => {
  const empty = {};
  assert.deepEqual(add(empty, apple), { apple: 1 });
  assert.deepEqual(add({ apple: 1 }, apple, 2), { apple: 3 });
  assert.deepEqual(empty, {});
});

test('quantities never go past the stock', () => {
  assert.deepEqual(add({ apple: 5 }, apple), { apple: 5 });
  assert.deepEqual(setQuantity({}, apple, 99), { apple: 5 });
});

test('sold out fruit cannot be added', () => {
  assert.deepEqual(add({}, pear), {});
});

test('a quantity of zero removes the line', () => {
  assert.deepEqual(setQuantity({ apple: 2 }, apple, 0), {});
});

test('remove takes out only that fruit', () => {
  assert.deepEqual(remove({ apple: 2, melon: 1 }, 'apple'), { melon: 1 });
});

test('count adds up every line', () => {
  assert.equal(count({ apple: 2, melon: 3 }), 5);
});

test('small orders pay for delivery', () => {
  assert.deepEqual(totals({ apple: 2 }, fruits), { subtotal: 90, discount: 0, delivery: 295, total: 385 });
});

test('delivery is free from fifteen pounds', () => {
  assert.deepEqual(totals({ melon: 3 }, fruits), { subtotal: 1500, discount: 0, delivery: 0, total: 1500 });
});

test('an empty basket costs nothing', () => {
  assert.deepEqual(totals({}, fruits), { subtotal: 0, discount: 0, delivery: 0, total: 0 });
});

test('discount codes ignore case and spaces', () => {
  assert.equal(discountFor(' pixel10 ', 1000), 100);
  assert.equal(discountFor('FRUITY25', 90), 23);
});

test('an unknown code takes nothing off', () => {
  assert.equal(discountFor('FREEMELON', 1000), 0);
});

test('free delivery is judged after the discount', () => {
  assert.deepEqual(totals({ melon: 3 }, fruits, 'PIXEL10'), {
    subtotal: 1500,
    discount: 150,
    delivery: 295,
    total: 1645,
  });
});
