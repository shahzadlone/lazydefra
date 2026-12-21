class Lazydefra < Formula
  desc "Keyboard-driven terminal workspace for DefraDB nodes"
  homepage "https://github.com/sourcenetwork/lazydefra"
  url "https://github.com/sourcenetwork/lazydefra/archive/refs/tags/v0.2.0.tar.gz"
  sha256 "1344d7b5389d793285038a79fe26db312127b8e380b0826a358d40b83c7f8d71"
  license any_of: ["MIT", "Apache-2.0"]

  depends_on "rust" => :build
  uses_from_macos "python" => :build

  def install
    system "cargo", "install", *std_cargo_args
    man1.install "man/lazydefra.1"
    man5.install "man/lazydefra.5"
    # v0.2.0 assumes rustup's layout. Homebrew installs rustc's docs separately.
    inreplace "scripts/notices.py", "share/doc/rust/", "share/doc/rustc/"
    target = Utils.safe_popen_read("rustc", "--print", "host-tuple").strip
    system "python3", "scripts/notices.py", target, "."
    pkgshare.install "LICENSE-MIT", "LICENSE-APACHE", "THIRD-PARTY-NOTICES.txt", "COPYRIGHT-library.html"
  end

  test do
    assert_equal "lazydefra #{version}", shell_output("#{bin}/lazydefra --version").strip
    system bin/"lazydefra", "-c", testpath/"workspace.toml", "--init"
    system bin/"lazydefra", "-c", testpath/"workspace.toml", "--check"
    assert_path_exists man1/"lazydefra.1"
    assert_path_exists man5/"lazydefra.5"
    assert_match "LazyDefra Cargo dependencies", (pkgshare/"THIRD-PARTY-NOTICES.txt").read
    assert_path_exists pkgshare/"COPYRIGHT-library.html"
  end
end
