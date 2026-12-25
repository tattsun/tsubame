# Security policy

## Reporting a vulnerability

Please report a vulnerability privately, through GitHub's private
vulnerability reporting: on this repository's **Security** tab, choose
**Report a vulnerability**. Do not open a public issue, pull request or
discussion for it. Reports in Japanese or English are welcome.

If that button is not there, open an ordinary issue that says only that
you have a security problem to report, with no details, and you will be
given a private way to send them.

Please include what is affected (the version, or the commit), what an
attacker can do, and the steps to reproduce it. Do not include text that
someone else typed.

## What counts

tsubame is an input method: it sees everything typed while it is selected.
Among the things worth a private report:

- anything typed, or the user's dictionary and learning, reaching another
  user, another computer, a log, or a sandboxed application beyond what
  [docs/ipc-security.md](docs/ipc-security.md) allows;
- a way for another program to talk to the engine host as if it were the
  user, or to make tsubame's code run in a place it should not;
- the updater installing anything that this project did not publish
  ([docs/updater.md](docs/updater.md));
- the installer's elevated steps being steered by a user
  ([docs/installer.md](docs/installer.md#what-runs-elevated)).

What tsubame promises, and its known limits, are in those documents.

## How far to trust it

Much of tsubame's code was written with the help of AI, and no person has
done a security audit of it. The automatic checks in this repository find
some mistakes, not all.

## Supported versions

tsubame is in beta. Fixes go into the next release; only the latest
release is supported.

---

脆弱性は公開の Issue に書かず、このリポジトリの **Security** タブの
**Report a vulnerability**（GitHub の非公開の脆弱性報告）から知らせてください。
そのボタンがないときは、詳しいことは書かずに「セキュリティの問題を報告したい」
とだけ Issue に書いてください。非公開で送る方法をお知らせします。

tsubame のコードの多くは AI の助けを借りて書いていて、人によるセキュリティの
監査は受けていません。このリポジトリの自動の検査で見つかるのは、間違いの一部です。
