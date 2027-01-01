// Keep one shared wallet UI. Strip the platform-specific sections before
// embedding it. Fail the build when an upstream change breaks the boundaries.
pub fn build() {
    println!("cargo:rerun-if-changed=macos/menu.m");
    println!("cargo:rerun-if-changed=src/ui.html");
    cc::Build::new()
        .file("macos/menu.m")
        .flag("-fobjc-arc")
        .compile("wallet_menu");
    let mut page = std::fs::read_to_string("src/ui.html")
        .unwrap()
        .replace("\r\n", "\n");
    for (from, to) in [
        (
            r#"<div class="rail-group rail-one" data-g="mining">"#,
            r#"<div class="rail-group rail-one" data-g="community">"#,
        ),
        (r#"<div id="tab-mining""#, r#"<div id="tab-netmap""#),
        (r#"<div id="mmode""#, r#"<div id="toast""#),
        ("/* Which wallet the miner pays", "async function renameW("),
        (
            "/* The miner is asked to stop",
            "/* Which nodes (and which Bitcoin",
        ),
        ("const m=S.miner||{}; mnWho(m);", "renderValue();"),
        ("mining:[T(\"Mining\"),", "network:[T("),
        (
            "const want=$('mAuto')",
            "try{ localStorage.setItem('gk-upd-seen'",
        ),
    ] {
        let i = page
            .find(from)
            .unwrap_or_else(|| panic!("Missing UI section {from}"));
        let end = page[i..]
            .find(to)
            .unwrap_or_else(|| panic!("Unclosed UI section {from}"));
        page.replace_range(i..i + end, "");
    }
    // Surface the existing exchange totals above the book instead of behind
    // the depth chart disclosure. Preserve the shared data and translations.
    let start = page.find(r#"<section class="sw-totals""#).unwrap();
    let end = start + page[start..].find("</section>").unwrap() + "</section>".len();
    let totals = page[start..end].replace("sw-totals", "glass card sw-totals mac-summary");
    page.replace_range(start..end, "");
    page.insert_str(page.find(r#"<div class="mk-main">"#).unwrap(), &totals);
    let mut out = String::new();
    for line in page.lines() {
        if [
            "if(S.miner) mmRender()",
            "id=\"wlMine\"",
            "class=\"glass task\" onclick=\"goTab('mining')",
            "if(t==='mining') nmMount",
            "jobs.push(loadMining())",
            "pvRow('note', T(\"Mining\")",
            "id=\"mAuto\"",
            "function setAuto(",
            "if(S.settings && document.activeElement!==$('autoUpd'))",
            "$('uMine').textContent",
            "id=\"uMineBox\"",
            "chk('pvAuto'",
            "gk-auto-told",
            "const auto=!!(S.settings&&S.settings.auto_update)",
            "The running miner pays this wallet.",
        ]
        .iter()
        .any(|s| line.contains(s))
        {
            continue;
        }
        let replacement = if line.contains("id=\"autoUpd\"") {
            "</div>"
        } else if line.contains("The wallet looks for a release every ten minutes.") {
            r#"<p class="hero-note">This macOS preview checks GitHub every ten minutes. Install updates manually after verifying the download. Finish any swaps before quitting.</p>"#
        } else if line.contains("Every line of the node, wallet and miner") {
            r#"<p class="muted">macOS preview · No miner · No Apple Developer ID or notarization. Keep recovery words offline.</p>"#
        } else if line.contains("You have {version}. The update was signed") {
            "body:`<p class=\"mtext\">Check the release for a macOS download. Verify it before replacing the app.</p>"
        } else if line.contains("const f=m.running&&m.hashrate") {
            "$('oShare').textContent=fmtN(S.synced_height||0);"
        } else if line.contains("$('oShareSub').textContent") {
            "$('oShareSub').textContent=S.settings?.mode==='full'?T('Full node'):T('Light (verified)');"
        } else {
            line
        };
        out.push_str(replacement);
        out.push('\n');
    }
    for (from, to) in [
        ("'trades','mining','network'", "'trades','network'"),
        ("if(t==='mining') loadMining();", ""),
        ("||t==='mining'", ""),
        ("'netmap','mining'", "'netmap'"),
        ("$('mat').textContent=S.maturity;", ""),
        ("fitBig($('rUnpaid'));", ""),
        ("'getmininginfo',", ""),
        (
            "@media (max-width:1240px){\n  .mk-top",
            "@media (max-width:1580px){\n  .mk-top",
        ),
        ("Your share of mining", "Verified height"),
        (
            "const body={to:$('to').value, amount:$('amount').value, memo:$('memo').value};",
            "const body={to:$('to').value, amount:$('amount').value, memo:$('memo').value, expected_address:S.address, intent:macIntent()};",
        ),
        (
            "$('cV').textContent=v??'-';",
            "macWalletStatus(S); $('cV').textContent=v??'-';",
        ),
        (
            "if(GNR_SENDING) return; GNR_SENDING=true;",
            "if(GNR_SENDING) return; if(!S.wallet_ready) return toast(T('Wait for verified sync before sending.'),true); GNR_SENDING=true;",
        ),
        (
            "Exchange details: totals, depth and how the board works",
            "Market depth and how the board works",
        ),
        (
            "Every wallet is a full node and helps the network: it checks the whole chain itself, other nodes can connect to it and sync from it, and it asks your router to open its port (NAT-PMP or UPnP) so nodes on the internet can reach it too. It needs about 1 GB of disk. Until it has caught up, the wallet reads from genoryn.io.",
            "Full node checks the whole chain on this Mac. Until it catches up, the wallet reads from its configured sources. Incoming connections and automatic router port mapping start off.",
        ),
        (
            "st==='syncing'?pct+' %':T(\"Full node\")",
            "st==='syncing'?T(\"Full node\")+' · '+pct+' %':T(\"Full node\")",
        ),
        (
            "Close the wallet, node and miner",
            "Close the wallet and node",
        ),
        (" The miner keeps running either way.", ""),
        (" The miner keeps running.", ""),
        (
            "The miner and your own node stop too. To keep mining, just close the window instead.",
            "Your node and any pending swap monitoring will stop too.",
        ),
        (
            "Changes at once: mining, sync and swaps",
            "Changes at once: sync and swaps",
        ),
        (" and mining earnings", ""),
        (
            "Automatic updates wait until every swap is finished.",
            "Finish swaps before replacing this app.",
        ),
    ] {
        out = out.replace(from, to);
    }
    let from = out.find("async function sendOnce(){").unwrap();
    let end = from + out[from..].find("if(sent) sentDialog").unwrap();
    let payment = out[from..end]
        .replace("const ok=await ask(", "if(!Number.isSafeInteger(feeG)||feeG<=0||!Number.isSafeInteger(plan.merges)||plan.merges<0||!Number.isSafeInteger(plan.total_fee)||plan.total_fee!==feeG*(plan.merges+1)) return toast(T('Check the network fee and try again.'),true); body.fee=(feeG/1e8).toFixed(8); body.max_merges=plan.merges; const ok=await ask(")
        .replace("gnrShort(feeG)", "gnrShort(plan.total_fee)")
        .replace("Math.round(amt*1e8)+feeG", "Math.round(amt*1e8)+plan.total_fee")
        .replace("Math.round(amt*1e8)-feeG", "Math.round(amt*1e8)-plan.total_fee")
        .replace("sent = await api('/api/send',body);", "sent = await api('/api/send',body); if(typeof sent?.txid==='string' && sent.txid.trim()) macClearIntent();")
        .replace("catch(e){ toast(e.message,true) }", "catch(e){ macPaymentError(e); }");
    assert!(
        payment.contains("body.max_merges")
            && payment.contains("macClearIntent();")
            && payment.contains("macPaymentError(e)")
    );
    out.replace_range(from..end, &payment);
    out = out.replace(
        "if(sent) sentDialog({txid: sent.txid, amount: Math.round(amt*1e8), fee: feeG",
        "if(sent) sentDialog({txid: sent.txid, amount: Math.round(amt*1e8), fee: plan.total_fee",
    );
    assert!(out.contains("macWalletStatus(S)") && out.contains("expected_address:S.address"));
    assert!(out.contains("function renderBook(){"));
    assert!(out.contains("const all=BD.offers||[];"));
    out = out.replace("</head>", concat!("<style>", include_str!("market.css"), "</style></head>"))
        .replace("function renderBook(){", concat!(include_str!("market.js"), "\nfunction renderBook(){\n  document.querySelector('.mac-summary').hidden = !BD.offers_loaded;\n  macBookTotals(BD.offers || [], BD.offers_loaded, btcUsd());"));
    for forbidden in [
        "/api/miner/",
        "/api/devices",
        "minerStart(",
        "$('mat')",
        "tab-mining",
        "loadMining(",
        "minerStop(",
        "/api/update/auto",
    ] {
        assert!(
            !out.contains(forbidden),
            "Unexpected macOS control: {forbidden}"
        );
    }
    assert!(out.contains("data-tab=\"market\"") && out.contains("/api/board"));
    std::fs::write(
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("mac.html"),
        out,
    )
    .unwrap();
}
