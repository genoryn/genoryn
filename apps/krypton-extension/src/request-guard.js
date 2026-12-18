/* All page mutations share one gate. Reads remain responsive during a long payment.
   Checking the active id and running a mutation under the same gate prevents another
   tab from changing the wallet between confirmation and execution. No secret is kept. */
export function createRequestGuard() {
  let tail = Promise.resolve(), generation = 0;
  const identityMutation = /^\/api\/(create|unlock|lock|wallets\/(add|import|remove|use|unlock|lock|lock-all))(\?|$)/;
  const changed = () => { throw new Error("The active wallet changed. Review this action again."); };
  const runGuarded = (engine, message) => {
    const run = async () => {
      const started = generation, scopedRead = message.method === "GET" && message.walletId != null;
      const checkWallet = async () => {
        if (message.walletId == null) return;
        if (typeof message.walletId !== "string" || !message.walletId || message.walletId.length > 128) throw new Error("bad request");
        const wallets = JSON.parse(await engine.handle("GET", "/api/wallets?_poll=1", ""));
        if (wallets.active !== message.walletId) changed();
      };
      await checkWallet();
      if (scopedRead && started !== generation) changed();
      // Even A -> B -> A invalidates a read that overlapped the switches. This counter
      // changes only within the mutation gate; it resets with the worker/engine.
      if (message.method === "POST" && identityMutation.test(message.path)) generation++;
      const result = await engine.handle(message.method, message.path, message.body == null ? "" : JSON.stringify(message.body));
      if (scopedRead) {
        if (started !== generation) changed();
        await checkWallet();
        if (started !== generation) changed();
      }
      return result;
    };
    if (message.method !== "POST") return run();
    const result = tail.then(run);
    tail = result.then(() => {}, () => {});
    return result;
  };
  // Also invalidate a balance review that spans separate local reads and a
  // wallet switch in another extension tab, even when it switches back.
  runGuarded.generation = () => generation;
  return runGuarded;
}
