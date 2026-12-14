// Mainnet builds are payment wallets. The build sets this to false only for
// isolated mock, devnet and testnet builds that exercise the exchange engine.
export const PAYMENTS_ONLY = true;

export function allowedRoute(path) {
  // Existing commitments must still be cancellable, finishable and refundable.
  const route = path.split("?", 1)[0];
  return !PAYMENTS_ONLY || !/^\/api\/(?:quick(?:\/|$)|board\/(?:publish|take)$|swap\/(?:request|accept)$|vaults\/create$)/.test(route);
}
