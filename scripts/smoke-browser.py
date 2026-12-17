#!/usr/bin/env python3
"""Real Chromium browser acceptance on a disposable portable installation."""
import argparse
import io
import json
import zipfile
import re
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request

from playwright.sync_api import sync_playwright, expect


BUTTON_CONTRAST = Path(__file__).with_name("button-contrast.js").read_text()


def check_button_states(page, button, description):
    expect(button).to_be_visible()
    expect(button).to_be_enabled()

    def check(state, focused=False):
        result = button.evaluate(BUTTON_CONTRAST)
        assert result["text"], f"{description}: empty label in {state}"
        assert result["contrast"] >= 4.5, f"{description} in {state}: {result}"
        if focused:
            assert result["focusVisible"] and result["outline"] != "none" and result["outlineWidth"] >= 2, (
                f"{description}: missing keyboard focus: {result}"
            )

    page.evaluate("document.activeElement?.blur()")
    page.mouse.move(0, 0)
    check("default")
    button.hover()
    check("hover")
    page.mouse.move(0, 0)
    page.keyboard.press("Tab")
    button.focus()
    check("keyboard focus", focused=True)
    button.evaluate("el => el.blur()")


def check_button_design(page, origin, list_id):
    # Exercise the actual scoped styles in both themes and with different accents.
    page.goto(origin + f"/label-lists/{list_id}")
    print_button = page.get_by_role("button", name="Print", exact=True)
    expect(print_button).to_be_enabled()
    for theme, accent in (("dark", "blue"), ("light", "purple"), ("dark", "green"), ("light", "green")):
        page.evaluate(
            "([theme, accent]) => { document.documentElement.dataset.theme = theme; document.documentElement.dataset.accent = accent }",
            [theme, accent],
        )
        check_button_states(page, print_button, f"Print {theme}/{accent}")
        check_button_states(page, page.locator(".btn-save").first, f"Save {theme}/{accent}")

    # Buttons in headers must remain separated and within a narrow viewport.
    page.set_viewport_size({"width": 320, "height": 800})
    layout = page.locator(".print-actions").evaluate("""group => {
      const rects = [...group.children].map(el => el.getBoundingClientRect()).filter(r => r.width && r.height);
      return {
        outside: rects.some(r => r.left < -1 || r.right > innerWidth + 1),
        overlap: rects.some((a, i) => rects.slice(i + 1).some(b =>
          a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top))
      };
    }""")
    assert not layout["outside"] and not layout["overlap"], f"Print actions on mobile: {layout}"
    page.set_viewport_size({"width": 1280, "height": 800})

    page.goto(origin + "/label-lists")
    check_button_states(page, page.locator(".btn-add").first, "Add label list")
    blank = page.locator(".blank-btn").first
    check_button_states(page, blank, "Blank labels")
    blank.focus()
    page.keyboard.press("Enter")
    choice = page.locator(".blank-item").first
    expect(choice).to_be_visible()
    page.keyboard.press("Tab")
    expect(choice).to_be_focused()
    page.keyboard.press("Escape")
    expect(blank).to_be_focused()
    expect(blank).to_have_attribute("aria-expanded", "false")
    page.goto(origin + "/backups")
    check_button_states(page, page.locator(".btn-confirm:enabled").first, "Backup confirmation")
    page.goto(origin + "/items")
    check_button_states(page, page.locator(".btn-filters").first, "Item filters")


def run(binary):
    with tempfile.TemporaryDirectory(prefix="homestore-browser-") as tmp:
        root = Path(tmp)
        executable = root / binary.name
        shutil.copy2(binary, executable)
        for directory in ("frontend", "fonts"):
            shutil.copytree(binary.parent / "data" / directory, root / "data" / directory)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        with (root / "server.log").open("wb") as stream:
            proc = subprocess.Popen([str(executable), "--console", "--port", str(port)],
                                    cwd=root, stdout=stream, stderr=subprocess.STDOUT)
            try:
                for _ in range(160):
                    if proc.poll() is not None:
                        raise AssertionError("Server exited before setup")
                    try:
                        with urllib.request.urlopen(origin + "/api/setup", timeout=1) as r:
                            if r.status == 200:
                                break
                    except OSError:
                        time.sleep(.25)
                else:
                    raise AssertionError("Setup startup timeout")

                with sync_playwright() as pw:
                    browser = pw.chromium.launch(headless=True)
                    context = browser.new_context(viewport={"width": 390, "height": 844}, is_mobile=True, has_touch=True)
                    page = context.new_page()
                    page.set_default_timeout(20000)
                    page.goto(origin + "/setup.html")
                    identity = page.request.get(origin + "/api/version")
                    assert identity.ok, identity.text()
                    version_title = "HomeStore v" + identity.json()["version"]
                    expect(page).to_have_title(version_title)
                    # Wait for the default dictionary and available languages.
                    expect(page.locator("#submit")).not_to_have_text("")
                    page.select_option("#locale", "en")
                    expect(page.locator("#submit")).to_have_text("Check and start")
                    page.locator("#submit").click()
                    expect(page.locator(".mode-btn--search")).to_have_text("Search", timeout=60000)
                    expect(page.locator(".mode-btn--writeoff")).to_be_enabled()
                    expect(page).to_have_title(version_title)
                    assert page.request.get(origin + "/api/health").json()["version"] == identity.json()["version"]
                    code = "4607131330097"
                    response = page.request.post(origin + "/api/item", data={"title": "Browser fixture", "quantity": 10, "codes": [code]})
                    assert response.ok, response.text()
                    iid = response.json()["data"]["payload"]["id"]

                    def scan(value):
                        # Deliver physical key events and explicit scanner suffix.
                        page.evaluate("document.activeElement?.blur()")
                        for digit in value:
                            page.keyboard.press(digit)
                        page.keyboard.press("Enter")

                    page.locator(".mode-btn--writeoff").click()
                    expect(page.locator(".mode-btn--writeoff.mode-btn--active")).to_be_visible()
                    scan(code)
                    scan(code)
                    expect(page.locator(".scan-row__count")).to_have_value("2")
                    # Opening a card must not silently discard an unfinished batch.
                    decisions = []
                    def stay(dialog):
                        decisions.append(dialog.message)
                        dialog.dismiss()
                    page.once("dialog", stay)
                    page.locator(".scan-row .item-card__title--link").click()
                    expect(page.locator(".scan-row__count")).to_have_value("2")
                    assert decisions and "unsaved stock operation" in decisions[0]
                    assert page.url.rstrip("/") == origin
                    # An unknown scan must not delete the pending batch.
                    scan("9999999999999")
                    expect(page.locator(".scan-queue-status")).to_have_count(0)
                    expect(page.locator(".scan-row__count")).to_have_value("2")
                    # Simulate a real connection interruption at the browser.
                    pattern = re.compile(r"/api/code/search(?:\?|$)")
                    page.route(pattern, lambda route: route.abort("failed"))
                    scan(code)
                    resume = page.get_by_role("button", name="Resume processing")
                    expect(resume).to_be_visible(timeout=30000)
                    expect(page.locator(".scan-row__count")).to_have_value("2")
                    page.unroute(pattern)
                    resume.click()
                    expect(page.locator(".scan-row__count")).to_have_value("3")
                    expect(page.locator(".scan-queue-status")).to_have_count(0)
                    page.locator(".scan-submit").click()
                    expect(page.locator(".scan-row--done")).to_have_count(1)
                    expect(page.locator(".scan-row__residue")).to_contain_text("7")
                    card = page.request.get(origin + f"/api/item/{iid}").json()["data"]
                    assert card["payload"]["quantity"] == 7
                    # Verify that a new browser session still sees server state.
                    other = browser.new_page(viewport={"width": 1280, "height": 800})
                    other.goto(origin + "/")
                    expect(other.locator(".mode-btn--writeoff.mode-btn--active")).to_be_visible(timeout=30000)
                    other.locator(".mode-btn--search").click()
                    expect(other.locator(".mode-btn--search.mode-btn--active")).to_be_visible()
                    other.evaluate("document.activeElement?.blur()")
                    for digit in code:
                        other.keyboard.press(digit)
                    other.keyboard.press("Enter")
                    expect(other.locator(".found")).to_contain_text("Browser fixture")
                    expect(other.locator(".found .item-card__stock")).to_contain_text("7")
                    # Series form reuses the ordinary fields and creates the print list.
                    page.goto(origin + "/stores")
                    page.get_by_role("link", name="Create series", exact=True).click()
                    expect(page.get_by_role("tab", name="Series")).to_have_attribute("aria-selected", "true")
                    count = page.locator('.series-fields input[type="number"]')
                    expect(count).to_have_value("1")
                    preset = next(p for p in page.request.get(origin + "/api/label-preset").json()["data"]
                                  if 1 <= p["labels_per_sheet"] <= 100)
                    page.locator(".series-fields select").select_option(str(preset["id"]))
                    step = str(preset["labels_per_sheet"])
                    expect(count).to_have_attribute("min", step)
                    expect(count).to_have_attribute("step", step)
                    expect(count).to_have_value(step)
                    page.locator(".series-fields input[type=text]").first.fill("Browser shelf {51}")
                    count.fill(str(int(step) * 2))
                    page.locator(".series-fields input[type=text]").last.fill("Browser shelf labels")
                    page.get_by_role("tab", name="Main parameters", exact=True).click()
                    page.get_by_role("tab", name="Series", exact=True).click()
                    expect(count).to_have_value(str(int(step) * 2))
                    page.get_by_role("button", name="Create series", exact=True).click()
                    expect(page).to_have_url(re.compile(r"/label-lists/\d+$"), timeout=30000)
                    list_id = int(page.url.rsplit("/", 1)[-1])
                    label_list = page.request.get(origin + f"/api/label-list/{list_id}").json()["data"]
                    assert label_list["title"] == "Browser shelf labels"
                    assert len(label_list["stores"]) == int(step) * 2
                    assert all(s["code"] for s in label_list["stores"])
                    assert {s["title"] for s in label_list["stores"]} == {f"Browser shelf {i}" for i in range(51, 51 + int(step) * 2)}
                    # Membership is editable directly in either card. The
                    # copied store must reuse the original image, not its code.
                    shelf = label_list["stores"][0]
                    sid = shelf["id"]
                    svg = b'<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"><rect width="12" height="12" fill="blue"/></svg>'
                    uploaded = page.request.post(origin + f"/api/image/store/{sid}", multipart={
                        "file": {"name": "copy-photo.svg", "mimeType": "image/svg+xml", "buffer": svg}})
                    assert uploaded.ok, uploaded.text()
                    photo = uploaded.json()["data"]
                    page.goto(origin + f"/stores/{sid}?tab=labels")
                    label = page.locator(".membership-row").filter(has_text="Browser shelf labels").locator("input")
                    expect(label).to_be_checked()
                    label.uncheck()
                    expect(label).to_be_enabled()
                    assert not next(r for r in page.request.get(origin + f"/api/label-list/choices?kind=store&target={sid}").json()["data"] if r["id"] == list_id)["selected"]
                    label.check()
                    expect(label).to_be_enabled()
                    # A full sheet has a distinct, actionable print notification.
                    ready_notice = page.locator(".notification--print-ready")
                    expect(ready_notice).to_be_visible()
                    expect(ready_notice).to_have_attribute("role", "status")
                    expect(ready_notice).to_contain_text("Labels are ready to print")
                    expect(ready_notice).to_contain_text("Full sheets:")
                    print_link = ready_notice.get_by_role("link", name="Go to printing")
                    expect(print_link).to_have_attribute("href", f"/label-lists/{list_id}")
                    print_link.click()
                    expect(page).to_have_url(re.compile(rf"/label-lists/{list_id}$"))
                    check_button_design(other, origin, list_id)
                    page.goto(origin + f"/stores/{sid}?tab=labels")
                    page.get_by_role("link", name="Create a copy", exact=True).click()
                    page.get_by_role("tab", name="Labels", exact=True).click()
                    expect(page.locator(".membership-row").filter(has_text="Browser shelf labels").locator("input")).to_be_checked()
                    page.get_by_role("tab", name="Main parameters", exact=True).click()
                    page.locator("input[type=text]").first.fill("Browser copied shelf")
                    page.get_by_role("button", name="Save", exact=True).click()
                    expect(page).to_have_url(re.compile(r"/stores/\d+$"))
                    copy_id = int(page.url.rsplit("/", 1)[-1])
                    cloned = page.request.get(origin + f"/api/store/{copy_id}").json()["data"]
                    assert cloned["code"] and cloned["code"] != shelf["code"]
                    assert photo["id"] in [im["id"] for im in cloned["images"]]
                    assert copy_id != sid
                    assert next(r for r in page.request.get(origin + f"/api/label-list/choices?kind=store&target={copy_id}").json()["data"] if r["id"] == list_id)["selected"]
                    page.goto(origin + f"/items/{iid}?tab=labels")
                    item_label = page.locator(".membership-row").filter(has_text="Browser shelf labels").locator("input")
                    expect(item_label).not_to_be_checked()
                    item_label.check()
                    expect(item_label).to_be_enabled()
                    page.reload()
                    expect(item_label).to_be_checked()
                    item_label.uncheck()
                    expect(item_label).to_be_enabled()
                    assert not next(r for r in page.request.get(origin + f"/api/label-list/choices?kind=item&target={iid}").json()["data"] if r["id"] == list_id)["selected"]
                    # Import wizard: no empty retry panel, no permanent selects,
                    # group remapping and individual destinations survive navigation.
                    archive=io.BytesIO()
                    with zipfile.ZipFile(archive,"w",zipfile.ZIP_DEFLATED) as z:
                        z.writestr("manifest.json",json.dumps({"format":"homestore-item-pack-v1","items":["items/1.json","items/2.json"],"catalog":[{"kind":"vendor","name":"Wizard maker"}]}))
                        for n in (1,2):
                            z.writestr(f"items/{n}.json",json.dumps({"title":f"Wizard item {n}","category_path":["Wizard category"],"vendor":"Wizard maker"}))
                    page.goto(origin+"/item-import")
                    expect(page.locator(".retry-panel")).to_have_count(0)
                    page.locator('input[type=file]').set_input_files({"name":"wizard.zip","mimeType":"application/zip","buffer":archive.getvalue()})
                    page.get_by_role("button",name=re.compile("Read archive")).click()
                    expect(page.locator(".product-row")).to_have_count(2)
                    page.get_by_role("button",name=re.compile("^Next")).click()
                    expect(page.locator(".category-tree")).to_be_visible()
                    expect(page.locator(".import-wizard select")).to_have_count(0)
                    page.locator(".group-row").first.get_by_role("button",name="Change").click()
                    expect(page.locator(".inline-editor select")).to_have_count(1)
                    page.locator(".inline-editor select").select_option("custom")
                    page.locator(".inline-editor > input").fill("Wizard destination")
                    page.locator(".inline-editor .primary-action").click()
                    expect(page.locator(".item-tree-row .tree-target").first).to_contain_text("Wizard destination")
                    expect(page.locator(".item-tree-row .tree-target").last).to_contain_text("Wizard destination")
                    page.locator(".item-tree-row").last.get_by_role("button",name="Change").click()
                    page.locator(".inline-editor select").select_option("none")
                    page.locator(".inline-editor .primary-action").click()
                    expect(page.locator(".item-tree-row .tree-target").last).to_have_text("Uncategorized")
                    page.get_by_role("button",name=re.compile("^All \\(")).click()
                    expect(page.locator(".catalog-row")).to_have_count(1)
                    expect(page.locator(".import-wizard select")).to_have_count(0)
                    page.locator(".catalog-row").get_by_role("button",name="Change").click()
                    expect(page.locator(".inline-editor select")).to_have_count(1)
                    page.locator(".inline-editor .primary-action").click()
                    page.get_by_role("button",name=re.compile("^Next")).click()
                    expect(page.locator(".review-stats")).to_be_visible()
                    page.locator(".confirm-line input").check()
                    page.get_by_role("button",name="Import (2)",exact=True).click()
                    expect(page.locator(".success-notice")).to_contain_text("2")
                    expect(page.locator(".progress-box")).to_contain_text("Operation completed")
                    browser.close()
                print("Browser smoke passed: first-run English, mobile viewport, repeated scans, cancelled navigation, unknown code, network recovery and committed balance.")
            finally:
                proc.terminate()
                proc.wait(timeout=20)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    run(parser.parse_args().binary.resolve())
