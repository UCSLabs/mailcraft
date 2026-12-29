cask "mailcraft" do
  version "0.18.0"
  sha256 "3893ec6a9f449a9a22ef13b3ce8f245d04583e2d8fa27885ce464843a4f7ef4a"

  url "https://github.com/UCSLabs/mailcraft/releases/download/v#{version}/mailcraft-#{version}-macos-universal.dmg"
  name "MailCraft"
  desc "Mail, calendar, contacts and tasks program"
  homepage "https://mailcraft.work"

  livecheck do
    url :url
    strategy :github_latest
  end

  app "MailCraft.app"

  zap trash: [
    "~/Library/Application Support/MailCraft",
    "~/Library/Caches/MailCraft",
  ]
end