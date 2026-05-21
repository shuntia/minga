#!/usr/bin/env python3
"""Generate a Firebase refresh token for the minga project.

This script opens a browser for you to sign in with your school Google
account, then saves the resulting Firebase refresh token to /tmp/minga_refresh.

Requires: playwright (`pip install playwright && python3 -m playwright install chromium`)
"""
import json, os, sys, re, time, urllib.request, urllib.parse

API_KEY = "AIzaSyCQqKlvDCuwg3JpH9rirZBcFsC608vp1qg"
CLIENT_ID = "804167793453-cl0t4dlv9h0n3lbdpbh11jo4va1kak7o.apps.googleusercontent.com"

def post_json(url, data):
    req = urllib.request.Request(url, data=json.dumps(data).encode(),
                                 headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req) as resp:
        return json.loads(resp.read())

def sign_in_with_google(email, password):
    """Use Playwright to automate Google Sign-In, returns Firebase tokens."""
    from playwright.sync_api import sync_playwright

    with sync_playwright() as p:
        browser = p.chromium.launch(headless=False)
        context = browser.new_context()
        page = context.new_page()

        # Navigate to app.minga.io
        page.goto("https://app.minga.io", wait_until="networkidle")

        # Click "Sign in with Google" button
        # (the selector might differ; fall back to any button containing Google)
        try:
            btn = page.get_by_text("Google", exact=False)
            btn.click(timeout=10000)
        except:
            # Try broader selectors
            page.evaluate("""() => {
                const btns = document.querySelectorAll('button');
                for (const b of btns) {
                    if (b.textContent.includes('Google')) { b.click(); break; }
                }
            }""")

        page.wait_for_timeout(3000)

        # We should now be on Google's sign-in page (or a popup)
        # Handle popup
        popup = None
        try:
            popup = context.wait_for_event("page", timeout=5000)
        except:
            pass

        target = popup or page

        # Enter email
        target.wait_for_selector("input[type=email]", timeout=15000)
        target.fill("input[type=email]", email)
        target.click("#identifierNext")
        target.wait_for_timeout(2000)

        # Enter password
        target.wait_for_selector("input[type=password]", timeout=15000)
        target.fill("input[type=password]", password)
        target.click("#passwordNext")

        # Wait for redirect back to app.minga.io
        target.wait_for_timeout(8000)

        # Now extract the Firebase token from the browser's localStorage
        # Firebase stores tokens in indexedDB or localStorage
        fb_token = page.evaluate("""() => {
            const key = Object.keys(localStorage).find(k => k.startsWith('firebase:authUser'));
            return key ? JSON.parse(localStorage[key]) : null;
        }""")

        browser.close()

        if fb_token and fb_token.get("stsTokenManager", {}).get("refreshToken"):
            return fb_token["stsTokenManager"]["refreshToken"]
        return None

def main():
    email = os.environ.get("EMAIL") or (sys.argv[1] if len(sys.argv) > 1 else None)
    password = os.environ.get("PASSWD") or (sys.argv[2] if len(sys.argv) > 2 else None)

    if not email or not password:
        print("Usage: EMAIL=you@school.edu PASSWD=yourpass python3 scripts/gen_token.py")
        sys.exit(1)

    print("Signing in with Google via browser...")
    refresh_token = sign_in_with_google(email, password)

    if refresh_token:
        with open("/tmp/minga_refresh", "w") as f:
            f.write(refresh_token.strip())
        print(f"✓ Refresh token saved to /tmp/minga_refresh")
        print(f"  Token: {refresh_token[:60]}...")
    else:
        print("✗ Failed to get refresh token")

if __name__ == "__main__":
    main()
