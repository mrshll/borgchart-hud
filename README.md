# borgchart-hud

`brg-hud` is a standalone terminal page for the person who runs [borgchart](https://github.com/mrshll/borgchart) teams. It opens on Needs you and polls `brg status --json` every two seconds when the previous read has finished. It counts the distinct local trees found in the response and shows incomplete or failed reads. Messages, blocked members and pull request reviews are not checked yet.

## Install and run

Use a Unix terminal, Rust 1.89 or newer and `brg` on your PATH. Install from this checkout.

```sh
cargo install --locked --path .
```

Run the executable in an interactive shell outside a borgchart team.

```sh
brg-hud
```

Press `q` or `Ctrl-C` to quit. The integration tests use tmux on Linux and run against fake commands.
