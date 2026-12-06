#!/usr/bin/env python3
"""Drive the real WASM client in headless Chrome against a running server.

Plays a full race on a phone-sized screen (keyboard and touch-style input),
answers the question, reaches the reveal, signs up, checks the Ledger, opens
a private room, reads the legal pages and deletes the account. Fails on any
browser console error or uncaught exception. Screenshots go to SHOTS_DIR.

Needs: pip install playwright   (uses the installed Google Chrome)
Usage: python3 scripts/browser_test.py [http://127.0.0.1:3000]
"""

import os
import random
import re
import string
import sys
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:3000"
OUT = Path(os.environ.get("SHOTS_DIR", "browser-shots"))
OUT.mkdir(parents=True, exist_ok=True)
CHANNEL = os.environ.get("PW_CHANNEL", "chrome")

problems = []


def watch(page, label):
    def on_console(msg):
        if msg.type == "error":
            problems.append(f"[{label}] console error: {msg.text}")

    page.on("console", on_console)
    page.on("pageerror", lambda err: problems.append(f"[{label}] uncaught: {err}"))


def shot(page, name, full=False):
    page.screenshot(path=str(OUT / f"{name}.png"), full_page=full)
    print("screenshot", name)


def step(text):
    print(f"--- {text}", flush=True)


with sync_playwright() as p:
    browser = p.chromium.launch(channel=CHANNEL)

    # ---- phone-sized: the full journey -----------------------------------
    phone = browser.new_context(
        viewport={"width": 390, "height": 844}, device_scale_factor=2, has_touch=True
    )
    page = phone.new_page()
    watch(page, "phone")

    step("home")
    page.goto(BASE + "/")
    expect(page.get_by_role("heading", name="Rigged", exact=True)).to_be_visible(timeout=30_000)
    expect(page.locator(".account-link")).to_have_text("Sign up")
    shot(page, "01-home", full=True)

    step("lobby")
    page.get_by_role("link", name="Play now").click()
    expect(page.locator("canvas.arena")).to_be_visible()
    expect(page.get_by_text(re.compile(r"Next race in \d+s"))).to_be_visible(timeout=20_000)
    shot(page, "02-lobby")

    step("race")
    expect(page.locator(".hud .clock")).to_be_visible(timeout=20_000)
    expect(page.locator(".countdown")).to_be_hidden(timeout=10_000)
    page.keyboard.down("ArrowRight")
    page.wait_for_timeout(1500)
    page.keyboard.up("ArrowRight")
    box = page.locator("canvas.arena").bounding_box()
    page.mouse.move(box["x"] + box["width"] * 0.2, box["y"] + box["height"] * 0.8)
    page.mouse.down()
    page.wait_for_timeout(2500)
    page.mouse.up()
    shot(page, "03-race")

    # The canvas must actually show something: brass coins on paper, dark ink players.
    pixels = page.evaluate(
        """() => {
            const c = document.querySelector('canvas.arena');
            const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
            const near = (i, r, g, b) =>
                Math.abs(d[i] - r) < 14 && Math.abs(d[i + 1] - g) < 14 && Math.abs(d[i + 2] - b) < 14;
            let brass = 0, paper = 0, ink = 0;
            for (let i = 0; i < d.length; i += 4) {
                if (near(i, 0xc3, 0x9a, 0x3a)) brass++;
                else if (near(i, 0xf3, 0xee, 0xe2)) paper++;
                else if (d[i] < 140 && d[i + 1] < 140 && d[i + 2] < 140) ink++;
            }
            return { brass, paper, ink, total: d.length / 4 };
        }"""
    )
    print("canvas pixels", pixels)
    assert pixels["paper"] > pixels["total"] * 0.5, f"arena background missing: {pixels}"
    assert pixels["brass"] > 200, f"no coins drawn: {pixels}"
    assert pixels["ink"] > 2000, f"no players drawn: {pixels}"
    clock_before = page.locator(".hud .clock").inner_text()
    page.wait_for_timeout(2000)
    assert page.locator(".hud .clock").inner_text() != clock_before, "race clock is not ticking"

    step("question")
    expect(page.get_by_text("what decided your result?")).to_be_visible(timeout=90_000)
    shot(page, "04-question", full=True)
    page.get_by_role("button", name="Luck").click()

    step("reveal")
    expect(page.get_by_role("heading", name="Here is who had help")).to_be_visible(timeout=30_000)
    expect(page.locator(".reveal tbody tr")).to_have_count(6)
    expect(page.locator(".reveal tr.me")).to_contain_text("Luck")
    shot(page, "05-reveal", full=True)

    step("signup")
    username = "pw_" + "".join(random.choices(string.ascii_lowercase, k=8))
    page.get_by_role("link", name="Sign up to keep this on your ledger").click()
    page.get_by_label("Username").fill(username)
    page.get_by_label("Password").fill("browser-test-pw")
    page.locator("form button[type=submit]").click()
    expect(page).to_have_url(re.compile(r"/ledger$"), timeout=15_000)
    expect(page.locator(".account-link")).to_have_text(username)

    step("ledger")
    expect(page.locator(".stat").first).to_contain_text("1", timeout=15_000)
    expect(page.locator("table").last).to_contain_text("Luck")
    shot(page, "06-ledger", full=True)

    step("private room")
    page.locator(".wordmark").click()
    page.get_by_role("button", name="Open a private room").click()
    expect(page).to_have_url(re.compile(r"/play\?room=[A-Z0-9]{5}$"), timeout=15_000)
    expect(page.get_by_role("button", name="Start the race")).to_be_visible(timeout=15_000)
    code = page.url.rsplit("=", 1)[1]
    expect(page.locator(".share .code")).to_have_text(code)
    shot(page, "07-private-room")

    step("legal pages")
    page.get_by_role("link", name="Impressum").click()
    expect(page.get_by_role("heading", name="Impressum")).to_be_visible()
    expect(page.locator(".operator")).to_contain_text(os.environ.get("LEGAL_NAME", ""))
    shot(page, "08-impressum", full=True)
    page.get_by_role("link", name="Privacy", exact=True).click()
    expect(page.get_by_role("heading", name="Privacy", exact=True)).to_be_visible()
    shot(page, "09-privacy", full=True)

    step("delete account")
    page.get_by_role("button", name="Delete my data").click()
    page.get_by_role("button", name="Yes, delete everything").click()
    expect(page.get_by_text("Deleted. You now have a fresh, empty guest session.")).to_be_visible(timeout=15_000)
    expect(page.locator(".account-link")).to_have_text("Sign up", timeout=15_000)
    phone.close()

    # ---- desktop-sized: layout check ---------------------------------------
    step("desktop")
    desktop = browser.new_context(viewport={"width": 1366, "height": 900})
    page = desktop.new_page()
    watch(page, "desktop")
    page.goto(BASE + "/")
    expect(page.get_by_role("heading", name="Rigged", exact=True)).to_be_visible(timeout=30_000)
    shot(page, "10-desktop-home", full=True)
    page.get_by_role("link", name="Play now").click()
    expect(page.get_by_text(re.compile(r"Next race in \d+s"))).to_be_visible(timeout=20_000)
    shot(page, "11-desktop-lobby")
    desktop.close()
    browser.close()

if problems:
    print("\nBrowser problems:")
    print("\n".join(problems))
    sys.exit(1)
print("OK")
