"""Exercise the actual Windows wallet UI against two temporary Devnet wallets.

Requires Playwright for Python, Chromium and the binaries from devnet_receipts.py.
Never reuse a browser profile, production wallet, address or port.
"""
from time import perf_counter
from urllib.parse import urlsplit
from playwright.sync_api import sync_playwright

from devnet_receipts import Lab, check, log, synced


def until(page, expression):
    deadline = perf_counter() + 40
    while perf_counter() < deadline:
        if page.evaluate(expression):
            return
        page.wait_for_timeout(50)
    raise TimeoutError("Wallet state did not update: " + expression)


def page_for(browser, wallet, errors):
    page = browser.new_page(viewport={"width": 1366, "height": 768}, color_scheme="dark")
    page.set_default_timeout(25000)
    page.on("pageerror", lambda exc: errors.append(type(exc).__name__))
    origin = "http://127.0.0.1:" + str(wallet._port)

    def only_wallet(route):
        url = urlsplit(route.request.url)
        if url.scheme + "://" + url.netloc == origin:
            route.continue_()
        else:
            route.abort()

    page.route("**/*", only_wallet)
    page.add_init_script("localStorage.setItem('gk-auto-told','1');localStorage.setItem('gk-fx','low')")
    page.goto(origin + "/#" + wallet._token)
    until(page, "S.unlocked && S.network==='devnet' && S.active?.id && !!FEE.opts")
    page.locator("#sendBtn").wait_for(state="visible")
    return page


def run():
    with Lab() as lab, sync_playwright() as playwright:
        a, b = lab.wallet("a"), lab.wallet("b", 1)
        source, dest = a.create()["address"], b.create()["address"]
        payout = lab.wallet("blocks")
        miner = payout.create()["address"]
        payout.stop()
        log("Funding local sender")
        lab.mine(source, 4)
        lab.mine(miner, 3)
        height = lab.info()["height"]
        synced(a, height)
        synced(b, height)
        errors, sends = [], []
        browser = playwright.chromium.launch(headless=True)
        log("Testing real desktop pages")
        sender = page_for(browser, a, errors)
        receiver = page_for(browser, b, errors)
        receiver.evaluate("""() => {
          window.paySignals={notices:0, sounds:0, pending:0};
          const show=toast, play=sndPlay;
          toast=(m,...rest)=>{ if(m.includes('Incoming payment')) {
            paySignals.notices++; paySignals.pending=Date.now();
          } return show(m,...rest); };
          sndPlay=k=>{ if(k==='recv') paySignals.sounds++; return play(k); };
        }""")
        sender.on("request", lambda r: sends.append(r.method)
                  if urlsplit(r.url).path == "/api/send" else None)
        sender.locator("#to").fill(dest)
        sender.locator("#amount").fill("0.01000007")
        sender.locator("#sendBtn").click()
        sender.locator("#mPass").fill(a.password)
        check(not sends, "sent before review")
        start = perf_counter()
        sender.locator("#mOk").click()
        until(receiver, "paySignals.notices===1 && !$('bIncRow').classList.contains('hidden')")
        elapsed = perf_counter()-start
        check(receiver.evaluate("S.balance.total===0 && S.balance.spendable===0 && S.incoming.length===1 && S.incoming[0].value===1000007"), "premature credit")
        log(f"Pending displayed {elapsed:.3f}s from clicking Send now (isolated Devnet)")
        until(sender, "!GNR_SENDING && $('to').value==='' && $('amount').value===''")
        check(sends == ["POST"], "send count")
        receiver.wait_for_timeout(4200)
        check(receiver.evaluate("paySignals.notices===1 && paySignals.sounds===1"), "pending notification count")
        lab.mine(miner, 1)
        until(receiver, "S.balance.spendable===1000007 && S.balance.total===1000007 && $('bIncRow').classList.contains('hidden')")
        receiver.wait_for_timeout(4500)
        check(receiver.evaluate("paySignals.notices===1 && paySignals.sounds===1 && !S.incoming.length"), "duplicate confirmation notices")
        check(not errors, "desktop JavaScript errors")
        check(lab.info()["tip"] == lab.info(1)["tip"], "peer tip mismatch")
        browser.close()
        log("PASS review, one send, pending before credit, one sound event, confirmed once, same tip")
    check(not lab.root.exists(), "Devnet data cleanup")


if __name__ == "__main__":
    run()
