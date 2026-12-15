# Set up shortshift

Install shortshift, its toolchain, a code editor and the examples.

## Windows 10/11

### 1. Start the installer

Press the Windows key, type `PowerShell` and press Enter, then run the command, or
download the installer instead.

<!-- site:install windows -->
```console
PS> irm https://shortshift.doubularity.dev | iex
```

The installer opens after the download.

Alternatively, download [shortshift.exe](https://github.com/dsandall/shortshift_launcher/releases/latest/download/shortshift.exe)
and double-click it. If Windows shows **Windows protected your PC**, choose
**More info** → **Run anyway**.
<!-- /site:install -->

### 2. Choose your editor and install

Keep the defaults to use VSCodium, a code editor built from Visual Studio Code's
open-source code. To use Visual Studio Code instead, select it under **Editor**.
Click **Install**.

![Windows installer with the default options and Install button](../assets/guide/win-install.png)

### 3. Approve the administrator prompt

The prompt names **Windows PowerShell**. Choose **Yes**.

![Administrator prompt for Windows PowerShell](../assets/guide/win-uac.png)

### 4. Restart and let setup finish

Click **Restart now** when asked. It may show **Waiting...** while downloads finish.
After Windows restarts and you sign in, setup continues on its own.
Wait for **Setup is done** before opening the example.

![Restart prompt waiting for downloads to finish](../assets/guide/win-restart.png)

## Linux: Ubuntu, Debian or Arch

### 1. Open a terminal

Open your usual terminal (Ctrl+Alt+T on Ubuntu).

On Ubuntu or Debian, if `curl` is missing, run:

```console
~ $ sudo apt install curl
```

### 2. Run the installer

<!-- site:install linux -->
```console
~ $ curl -fsSL https://shortshift.doubularity.dev | sh
```
<!-- /site:install -->

### 3. Choose your tools and let setup finish

Answer the questions; Enter accepts each default. Setup installs Docker,
the toolchain, your editor and examples in `~/ss-examples`. It shows commands
that need `sudo` before running them. Follow its final instruction to open a
new terminal or log out and back in.

On Arch, setup installs VSCodium from the Arch User Repository (AUR) with `paru`
or `yay`, or prints the command if you have neither.

## macOS

Not available yet.

## Change or update your setup

Change your choices with `shortshift setup`. Update with `shortshift update`.

## When something fails

`shortshift doctor` checks the setup and prints a fix for each problem.

Next: [the 4-bit adder example](example-rca.md).
