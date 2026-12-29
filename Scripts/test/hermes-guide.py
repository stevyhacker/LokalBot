import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
from urllib.request import urlopen

from playwright.sync_api import sync_playwright


def check(browser, url, width):
    page = browser.new_page(viewport={"width": width, "height": 900}, permissions=["clipboard-read", "clipboard-write"])
    page.route("**/*", lambda route: route.continue_() if route.request.url.startswith(url) else route.abort())
    assert page.goto(url + "hermes").status == 200
    assert page.locator("link[rel=canonical]").get_attribute("href") == "https://www.lokalbot.com/hermes"
    json.loads(page.locator('script[type="application/ld+json"]').inner_text())
    assert page.evaluate("document.documentElement.scrollWidth") <= width, page.evaluate("""() =>
        [...document.querySelectorAll("body *")].filter(el => el.getBoundingClientRect().right > innerWidth)
            .map(el => [el.tagName, el.className, el.getBoundingClientRect().right]).slice(0, 12)""")
    assert page.locator("article a[data-download]").is_visible()
    assert page.locator("footer [href='/hermes']").count() == 1
    page.locator("[data-copy-text]").click()
    page.wait_for_function("document.querySelector('[data-copy-status]').textContent.length > 0")
    assert page.evaluate("navigator.clipboard.readText()") == page.locator("pre").inner_text()
    page.close()
    print(f"Verified guide at {width}px")


def main():
    root = Path(__file__).resolve().parents[2]
    url = "http://127.0.0.1:8794/"
    with subprocess.Popen([sys.executable, "Website/generator/serve-web.py", "8794"], cwd=root) as server:
        try:
            for _ in range(50):
                if server.poll() is not None:
                    raise RuntimeError("Guide preview stopped")
                try:
                    with urlopen(url + "hermes", timeout=2):
                        break
                except OSError:
                    time.sleep(0.1)
            with sync_playwright() as api:
                chrome = os.environ.get("CHROME_BIN") or shutil.which("google-chrome")
                browser = api.chromium.launch(executable_path=chrome)
                for width in (375, 1280):
                    check(browser, url, width)
                browser.close()
        finally:
            server.terminate()


if __name__ == "__main__":
    main()
