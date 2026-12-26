export const DELIVERY_PENCE = 295;
export const FREE_DELIVERY_FROM = 1500;

export function setQuantity(cart, fruit, quantity) {
  const allowed = Math.min(Math.max(quantity, 0), fruit.stock);
  return allowed === 0 ? remove(cart, fruit.id) : { ...cart, [fruit.id]: allowed };
}

export function add(cart, fruit, quantity = 1) {
  return setQuantity(cart, fruit, (cart[fruit.id] ?? 0) + quantity);
}

export function remove(cart, id) {
  const { [id]: _removed, ...rest } = cart;
  return rest;
}

export function count(cart) {
  return Object.values(cart).reduce((sum, quantity) => sum + quantity, 0);
}

export function totals(cart, fruits) {
  const subtotal = Object.entries(cart).reduce(
    (sum, [id, quantity]) => sum + fruits.find((fruit) => fruit.id === id).price * quantity,
    0,
  );
  const free = subtotal === 0 || subtotal >= FREE_DELIVERY_FROM;
  const delivery = free ? 0 : DELIVERY_PENCE;
  return { subtotal, delivery, total: subtotal + delivery };
}
