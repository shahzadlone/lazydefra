class Lazydefra < Formula
  desc "Keyboard-driven terminal workspace for DefraDB nodes"
  homepage "https://github.com/sourcenetwork/lazydefra"
  url "https://github.com/sourcenetwork/lazydefra/archive/refs/tags/v0.1.0.tar.gz"
  sha256 "0939e9ffb55564eda254aef5f51464fb6cf8a2c604db5b05ac3f0caf9d47c9dc"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
    man1.install "man/lazydefra.1"
    man5.install "man/lazydefra.5"
  end

  test do
    assert_equal "lazydefra #{version}", shell_output("#{bin}/lazydefra --version").strip
    system bin/"lazydefra", "-c", testpath/"workspace.toml", "--init"
    system bin/"lazydefra", "-c", testpath/"workspace.toml", "--check"
    assert_path_exists man1/"lazydefra.1"
    assert_path_exists man5/"lazydefra.5"
  end
end
