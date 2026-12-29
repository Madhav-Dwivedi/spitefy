# spitefy Setup Guide

Get `spitefy` connected to Spotify and playing audio on your PC in about **3 minutes**.

> **Offline only?** If you only want to play local audio files (`FLAC`, `MP3`, `OGG`, `WAV`, `M4A`, `AAC`), launch `spitefy` and click **Use Offline (Local Files)** at the bottom of the Setup Wizard — no Spotify account or API keys needed.

---

## Before you start

You need:
- A **Spotify Premium** account (required by Spotify for Personal-tier Web API apps, playback control, and Spotify Soloist)
- A web browser signed in to your Spotify account
- The official **Spotify app** on your phone or PC *(only needed once for 5 seconds if you set up Soloist local audio)*

### Why are there two things to copy?

Because `spitefy` is an independent open-source app with no shared developer credentials baked in, Spotify requires each user to connect with their own personal credentials:

| Credential | What it powers | Required? |
| --- | --- | --- |
| **Spotify Client ID** | Browsing your library, playlists, search, recommendations, queue, and controlling remote Spotify Connect devices | **Yes** (for Spotify features) |
| **Spotify Soloist API Key** | Playing Spotify audio **directly on this PC** without keeping the official Spotify app open | **Optional** (recommended; skip if you only control remote speakers) |

Both credentials stay strictly on your machine — your OAuth tokens and Soloist API key are stored in **Windows Credential Manager**, and `spitefy` **never** asks for your Spotify password or your app's **Client secret**.

---

## Part 1 — Create a Spotify Developer App (Client ID)

### 1. Open the Spotify Developer Dashboard

Go to **[developer.spotify.com/dashboard](https://developer.spotify.com/dashboard)**, sign in with your **Spotify Premium** account, and click **`Create app`** in the top-right corner.

![Spotify Developer Dashboard showing the Spotify Soloist API Key and Create app buttons](screenshots/setup/01-dashboard.png)

### 2. Fill out the Create app form

1. **App name:** Enter any name (for example, `spitefy`).
2. **App description:** Enter any short description (for example, `Personal desktop Spotify client`).
3. **Website:** Leave blank.
4. **Redirect URIs:** Paste this **exact** URI into the **Redirect URI** box:
   ```text
   http://127.0.0.1:5589/callback
   ```
   > **Important:** Click the **`Add`** button right next to the text box after pasting, or Spotify will not save the Redirect URI. Use `127.0.0.1` exactly (do **not** use `localhost` and do **not** add a trailing `/`).
5. Check **`I understand and agree with Spotify's Developer Terms of Service and Design Guidelines`**.
6. Click **`Save`**.

![Spotify Create app form with Redirect URI set to http://127.0.0.1:5589/callback](screenshots/setup/02-create-app.png)

### 3. Copy your Client ID

After saving, Spotify opens your app's **`Basic Information`** tab:

1. Under **Credentials**, click the copy icon next to **`Client ID`** (a 32-character letters-and-numbers string).
2. Confirm **Web API tier** shows **`Personal`**.
3. **Leave `Client secret` hidden** — `spitefy` uses PKCE and never needs your Client secret.

![App Basic Information tab highlighting Client ID and Personal Web API tier](screenshots/setup/03-basic-info-credentials.png)

*(Tip: If you ever need to double-check or fix your Redirect URI later, scroll down to **App details** on the same page and click **`Edit`**.)*

![App details section showing the saved Redirect URI](screenshots/setup/04-app-details-redirect-uri.png)

### 4. Sign in inside `spitefy`

1. Launch `spitefy` — the **Setup Wizard** opens automatically on first launch.
2. Paste your **Client ID** into **Step 1: Connect Spotify**.
3. Click **`Sign in with Spotify`**.
4. Approve access in the browser tab that opens. Once approved, `spitefy` connects automatically and moves to **Step 2**.

---

## Part 2 — Enable Local Audio with Spotify Soloist *(Optional, Recommended)*

Spotify Soloist is Spotify's official headless audio player. `spitefy` downloads and manages it automatically so your PC plays Spotify audio directly without needing the official Spotify app running in the background.

### 1. Copy your Spotify Soloist API Key

1. Go back to **[developer.spotify.com/dashboard](https://developer.spotify.com/dashboard)** and click **`Spotify Soloist API Key`** in the top-right corner — or open **[developer.spotify.com/dashboard/soloist](https://developer.spotify.com/dashboard/soloist)** directly.
2. If this is your first visit, accept Spotify's terms and click to generate your key.
3. Click **`Copy`** inside the **Your API key** box. *(Keep this key private — never share it or commit it to git.)*

![Spotify Soloist API Key page with the Copy button](screenshots/setup/06-soloist-api-key.png)

### 2. Paste your key into `spitefy`

1. In **Step 2: Local Audio (Soloist)** of the `spitefy` Setup Wizard, paste your Soloist API key.
2. Click **`Save Key & Start Soloist`**.
3. `spitefy` will automatically download the official `soloist.exe` binary from Spotify's CDN, configure your key securely, and start Soloist — you do **not** need to download Soloist manually.

### 3. Pair once in Spotify Connect

The very first time Soloist runs, Spotify requires a one-time local-network handshake to link your account:

1. Open the official **Spotify app** on your phone or on this PC (make sure both are on the **same Wi-Fi / local network**).
2. Click the **Connect** (speaker/device) icon in Spotify's bottom bar (or bottom-left of Now Playing on mobile).
3. Click **`spitefy`** in the device list.

![Spotify Connect device picker showing spitefy on the local network](screenshots/setup/07-connect-pair-spitefy.png)

As soon as you tap **`spitefy`**, the Setup Wizard switches to **Ready**. You can close the official Spotify app — you won't need to pair again unless you reset Soloist's session. Click **`Launch spitefy`** to start listening!

---

## Part 3 — Sharing your app with friends or family *(Optional)*

As the owner of your Spotify Developer app, you **do not** need to add yourself to **User Management**.

If you want to let someone else sign in to `spitefy` using your **Client ID** (Personal-tier apps allow up to **5 additional users**):

1. Open your app in the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard) and click the **`User Management`** tab.
2. Enter their **Full name** and the exact **Email** associated with their Spotify account, then click **`Add user`**.
3. Note: They will still need **Spotify Premium** to control playback or generate their own Soloist API key.

![Spotify Dashboard User Management tab for adding up to 5 users](screenshots/setup/05-user-management.png)

---

## Alternative: `.env` and Headless CLI Setup

If you prefer configuring `spitefy` from a terminal or pre-filling your Client ID for development:

1. Create a `.env` file in the repository root (already gitignored):
   ```dotenv
   SPOTIFY_CLIENT_ID=0123456789abcdef0123456789abcdef
   ```
2. Authenticate and save your Soloist API key via `spite-cli`:
   ```powershell
   cargo run -p spite-cli -- auth
   cargo run -p spite-cli -- soloist save-key <YOUR_SOLOIST_API_KEY>
   ```

---

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| **`INVALID_CLIENT: Invalid redirect URI`** in browser | Redirect URI was typed without clicking **`Add`**, used `localhost`, or has an extra trailing `/` | Open your app → **Basic Information** → **App details** → **`Edit`**, set Redirect URI to exactly `http://127.0.0.1:5589/callback`, click **`Add`**, then **`Save`**. |
| **`403 Forbidden`** after signing in | App owner doesn't have an active Spotify Premium plan, or the signed-in account isn't allowlisted | Verify the app owner has **Spotify Premium**. If signing in with a different Spotify account, add its email under **User Management**. |
| **Browser tab closed before finishing sign-in** | OAuth flow is still waiting on `127.0.0.1:5589` | Click **`Re-open Browser`** or **`Copy Sign-In Link`** in the Setup Wizard (or **`Cancel Sign-In`** to start over). |
| **`spitefy` doesn't appear in Spotify Connect** | Phone/PC is on a different network, guest Wi-Fi isolates devices, or Windows Firewall blocked Soloist | Put both devices on the same private network (or use the Spotify desktop app on the same PC), allow `soloist.exe` on Private networks if Windows Firewall prompts, and click **`Restart Soloist`**. |
| **Soloist says build expired** | Official Spotify Soloist builds have a 90-day lifecycle | Open **Settings → Spotify & Soloist** and click **`Install / Check Updates`** to grab the latest official build automatically. |
| **Re-opening the Setup Wizard later** | Want to re-run setup or switch accounts | Open **Settings (`Ctrl+,`) → Spotify & Soloist → `Open Setup Wizard`**. |
