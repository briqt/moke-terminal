# Android guide

**English** · [简体中文](android.zh-CN.md)

For what the app does, see the [feature table](../README.md#features). This page covers the parts that need some setup.

<img src="screenshot-connections.png" alt="Hosts" width="24%"> <img src="screenshot-tmux.png" alt="Remote sessions" width="24%"> <img src="screenshot-files.png" alt="Remote files" width="24%"> <img src="screenshot-appearance.png" alt="Appearance" width="24%">

## Install and update

Requires **Android 11 or newer** and an **arm64-v8a** device. Download `moke-terminal-<tag>.apk` from [Releases](https://github.com/mokelabs/moke-terminal/releases/latest) and follow the installation prompts.

Update checks include pre-releases by default if you installed one, and only stable releases otherwise. You can change **Include pre-releases** under **Settings → About**.

## Moving from the old app

Starting with 0.3.1, the package name is `com.mokelabs.terminal`, so Android installs it as a separate app next to 0.3.0 or older.

Keep the old app installed. Install and open the new app, then tap **Start moving** or **Update old app and move**. The old app is disabled after the move. Check your data in the new app before tapping **Uninstall old app**.

## Use built-in Tailscale

1. Open **Settings → Network**, add Tailscale, choose the official or a self-hosted control server, and log in.
2. Add or edit a host and tap the device icon in the **Host** field; the network is filled in with the device. You can also enter a Tailscale IP address or MagicDNS name and select the network under **Network**.

If the target has Tailscale SSH enabled and its policy permits the requested system user, choose **Tailscale SSH** authentication without a password or private key. This requires a direct connection over the selected network on port 22, without a jump host. Ordinary SSH still uses the password or private key configured for the host.

The built-in network is used only for connections of Moke Terminal; it does not provide network access for other apps.

## Use mosh

Install `mosh-server` on the remote host and make sure the device can reach its UDP ports, 60000–61000 by default. If `mosh-server` is missing or the first connection gets no response, you can switch to SSH for that session.

- **Proxies**: mosh needs a SOCKS5 proxy that supports UDP forwarding. HTTP, HTTPS and SOCKS4 proxies cannot carry it.
- **SSH jump hosts**: the jump host only carries the SSH connection that starts mosh. UDP traffic goes straight from the device to the target, which must be directly reachable.
- **Scrollback**: mosh synchronizes the current screen, so output that scrolls by quickly may be missing from the local history. Use tmux on the remote host to keep the full history.
- **Terminal colors**: mosh does not tell programs the colors of the terminal, so they may choose ones that are meant for a dark background.

## Session alerts

When a program in a background session rings the terminal bell or sends a notification, the app marks that session in the list and sends you a system notification. Alerts are on by default. You can turn them off with **Session alerts** under **Settings → Terminal & input**. Android also has to allow notifications from the app.

Programs that report their own status (OSC 7501) need no bell. The list shows whether they are working, waiting, finished or failed, and you get an alert for all but the first. mosh and tmux 3.8 or earlier do not pass these reports on, so the bell is still needed there.

If no alert arrives, check the following:

- **Have the program ring the bell**: many programs do not do so by default. Look for the notification method in the program's own settings and choose the terminal bell. With default settings, tmux and mosh pass on the bell but drop other notifications.
- **Test it**: run `sleep 5; printf '\a'` and switch to another session or app before it finishes. If you get an alert, the program is not ringing the bell.
- **tmux options**: if you changed `bell-action` or `visual-bell`, set them back to the defaults, `any` and `off`.
- **Connection**: no alert arrives while the session is disconnected. See the next section.

## Stay connected in the background

How long a session lasts depends on the network and on Android background restrictions. If sessions drop in the background or with the screen off, make sure **Ignore battery optimizations** and **Keep awake in background** are on under **Settings → Terminal & input**.

## Other notes

- **Telnet** uses `UTF-8` or `GB18030`, and also works over proxies, built-in Tailscale and SSH jump hosts. It is unencrypted and has no file, port forwarding or tmux features.
- **Proxies** can be HTTP, HTTPS, SOCKS4 or SOCKS5, selected per host.
- **Port forwarding** listens only on the device's loopback interface.
- **SSH keys** can be generated as Ed25519 or RSA 4096, or imported in OpenSSH, PEM, PKCS#8 and PPK formats.
- **Text editing** handles remote text files up to 5 MB. If the connection drops, reconnect in place and save without losing the draft.
- **Color schemes** have a dark and a light side and follow the theme. Those under **More** only change the dark one. With **High contrast** on, text that is hard to tell from its background is made lighter or darker. Some programs that are already running keep their earlier colors until they are restarted.
- **Languages** other than English and Simplified Chinese are machine-translated. [Corrections are welcome](../CONTRIBUTING.md#translations).
