/* This module never contacts a node or a site. The caller supplies an existing
   state snapshot and a read of the extension worker's local wallet registry.
   No request string goes to that worker. */
const fresh = (at, now, windowMs) =>
  Number.isSafeInteger(at) && at > 0 && at <= now && now - at <= windowMs;

export function shareableAtoms(state, registry, now = Date.now()) {
  const id = state?.active?.id, height = state?.synced_height;
  const atoms = state?.balance?.spendable;
  if (state?.network !== "mainnet" || !state.extension || state.unlocked !== true ||
      state.busy || state.error || !id || !state.walletEpoch ||
      state.walletEpoch !== registry?.walletEpoch || registry.active !== id ||
      !fresh(state.readAt, now, 12000) || !fresh(state.infoAt, now, 45000) ||
      !fresh(registry.readAt, now, 5000) || !Array.isArray(registry.wallets) ||
      !Number.isSafeInteger(height) || height < 1 || state.tip?.height !== height ||
      state.tip.network !== "mainnet" ||
      !Number.isSafeInteger(atoms) || atoms < 0 || atoms > 2100000000000000) return null;
  const wallet = registry.wallets.find(w => w?.id === id);
  if (!wallet?.active || wallet.unlocked !== true || wallet.balance_is_last_known !== false ||
      wallet.synced !== height || wallet.balance?.spendable !== atoms) return null;
  return atoms;
}

// A site label is just a claim until the user compares the code in their own
// browser. Check identity, consent and freshness on both sides of encryption.
export async function shareBalance(text, { state, registry, current, approve, copy }) {
  const view = globalThis.GNRView;
  const request = await view.request(text);
  const epoch = state()?.walletEpoch;
  const valid = () => current() && epoch && state()?.walletEpoch === epoch &&
    Date.now() < request.expires * 1000;
  const read = async () => {
    if (!valid()) throw Error("stale");
    const wallets = await registry();
    const atoms = shareableAtoms(state(), wallets);
    if (atoms === null || !valid()) throw Error("stale");
    return atoms;
  };
  const atoms = await read();
  if (!valid()) throw Error("stale");
  const consent = await approve(request, atoms);
  if (consent !== true) return false;
  if (await read() !== atoms || !valid()) throw Error("stale");
  const answer = await view.seal(text, "extension", atoms, null);
  if (await read() !== atoms || !valid()) throw Error("stale");
  await copy(answer);
  return true;
}
