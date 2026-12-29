class MailcraftCli < Formula
  desc "MailCraft command line: inspect, import, export, convert, run commands, Send/Receive, MCP server"
  homepage "https://mailcraft.work"
  url "https://github.com/UCSLabs/mailcraft/releases/download/v0.18.0/mailcraft-cli-0.18.0-macos-universal.zip"
  sha256 "3e78079ce7f1d6097dce08e32b909e22c73559d6b9cd47fb22745f9bfca41966"
  license "MIT OR Apache-2.0"
  depends_on :macos

  livecheck do
    url "https://github.com/UCSLabs/mailcraft/releases/latest"
    strategy :github_latest
  end

  def install
    # The release zip unpacks to one top-level folder, which Homebrew chdirs into, so the binary
    # sits at the build path's root; move it into libexec/ before pointing a wrapper at it.
    libexec.install "mailcraft-cli"
    bin.write_exec_script libexec/"mailcraft-cli"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/mailcraft-cli --version")
  end
end