cask "anchorgenius-crawl" do
  version "0.4.2"
  sha256 :no_check # Replace with release SHA-256 when publishing to a Homebrew tap

  url "https://github.com/AnchorGenius/crawl/releases/download/v#{version}/AnchorGenius-Crawl-#{version}-aarch64-apple-darwin.dmg"
  name "AnchorGenius Crawl"
  desc "Open-source native SEO crawler with optional AnchorGenius Cloud sync"
  homepage "https://anchorgenius.com/docs/crawl"

  app "AnchorGenius Crawl.app"

  zap trash: [
    "~/Library/Application Support/anchorgenius-crawl",
    "~/.local/share/anchorgenius-crawl",
  ]
end
