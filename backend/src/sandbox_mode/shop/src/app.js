import { add, count, FREE_DELIVERY_FROM, remove, setQuantity, totals } from './cart.js';
import { spriteSvg } from './sprites.js';

const money = new Intl.NumberFormat('en-GB', { style: 'currency', currency: 'GBP' });
const price = (pence) => money.format(pence / 100);
const $ = (selector) => document.querySelector(selector);

const response = await fetch('data/fruits.json');
if (!response.ok) throw new Error(`Could not load data/fruits.json: ${response.status}`);
const fruits = await response.json();
const byId = new Map(fruits.map((fruit) => [fruit.id, fruit]));

let cart = {};

$('#logo').innerHTML = spriteSvg('cherry');
$('#free-from').textContent = price(FREE_DELIVERY_FROM);
$('#products').innerHTML = fruits
  .map(
    (fruit) => `
      <li class="card ${fruit.stock === 0 ? 'sold-out' : ''}">
        ${spriteSvg(fruit.id)}
        <h3>${fruit.name}</h3>
        <p class="description">${fruit.description}</p>
        <p class="price">${price(fruit.price)}</p>
        <p class="stock" id="stock-${fruit.id}"></p>
        <button type="button" data-action="add" data-id="${fruit.id}" data-key="add-${fruit.id}"></button>
      </li>`,
  )
  .join('');

function renderProducts() {
  for (const fruit of fruits) {
    const left = fruit.stock - (cart[fruit.id] ?? 0);
    const button = $(`[data-key="add-${fruit.id}"]`);
    const label = fruit.stock === 0 ? 'Sold out' : left === 0 ? 'All in basket' : 'Add to basket';
    button.textContent = label;
    button.setAttribute('aria-label', `${label}: ${fruit.name}`);
    button.setAttribute('aria-disabled', left === 0);
    $(`#stock-${fruit.id}`).textContent = fruit.stock === 0 ? 'None in stock' : `${left} left`;
  }
}

function cartLine([id, quantity]) {
  const { name, price: each, stock } = byId.get(id);
  const button = (action, text, label, disabled = false) =>
    `<button type="button" data-action="${action}" data-id="${id}" data-key="${action}-${id}"
      aria-label="${label}" aria-disabled="${disabled}">${text}</button>`;
  return `
    <li class="line">
      ${spriteSvg(id)}
      <span class="line-name">${name}</span>
      <span class="line-price">${price(each * quantity)}</span>
      <span class="quantity">
        ${button('less', '−', `One fewer: ${name}`)}
        <span>${quantity}</span>
        ${button('more', '+', `One more: ${name}`, quantity === stock)}
      </span>
      ${button('remove', 'Remove', `Remove: ${name}`)}
    </li>`;
}

function render() {
  const lines = Object.entries(cart);
  const { subtotal, delivery, total } = totals(cart, fruits);

  renderProducts();
  $('#cart-lines').innerHTML = lines.map(cartLine).join('');
  $('#cart-empty').hidden = lines.length > 0;
  $('#cart-count').textContent = count(cart);
  $('#subtotal').textContent = price(subtotal);
  $('#delivery').textContent = subtotal > 0 && delivery === 0 ? 'Free' : price(delivery);
  $('#total').textContent = price(total);
  $('#checkout').setAttribute('aria-disabled', lines.length === 0);
}

function update(next, message) {
  const focused = document.activeElement?.dataset.key;
  cart = next;
  render();
  $('#message').textContent = message;
  // Re-rendering replaces the basket buttons, which would drop keyboard users back to the top.
  if (focused) ($(`[data-key="${focused}"]`) ?? $('#cart')).focus();
}

const inBasket = (next, fruit) => update(next, `${fruit.name}: ${next[fruit.id] ?? 0} in your basket.`);

const actions = {
  add: (fruit) => inBasket(add(cart, fruit), fruit),
  more: (fruit) => inBasket(add(cart, fruit), fruit),
  less: (fruit) => inBasket(setQuantity(cart, fruit, cart[fruit.id] - 1), fruit),
  remove: (fruit) => inBasket(remove(cart, fruit.id), fruit),
  checkout: () => {
    const { total } = totals(cart, fruits);
    update({}, `Pretend order placed! ${count(cart)} fruit for ${price(total)}. Nothing was charged.`);
  },
};

document.addEventListener('click', (event) => {
  const button = event.target.closest('button[data-action]');
  if (!button || button.getAttribute('aria-disabled') === 'true') return;
  actions[button.dataset.action](byId.get(button.dataset.id));
});

render();
