// GitHub counts requests for release assets, including repeat downloads.
export async function releaseDownloads(repository, request = fetch) {
  if (!/^[a-zA-Z0-9._-]+\/[a-zA-Z0-9._-]+$/.test(repository)) throw Error("Use owner/repository.")
  const files = []
  for (let page = 1; ; page++) {
    const response = await request(
      "https://api.github.com/repos/" + repository + "/releases?per_page=100&page=" + page,
      {
        headers: { Accept: "application/vnd.github+json", "User-Agent": "HYPEWave-download-summary" },
      }
    )
    if (!response.ok) throw Error("Release counts unavailable. GitHub returned " + response.status + ".")
    const releases = await response.json()
    for (const release of releases) {
      if (release.draft) continue
      for (const asset of release.assets) {
        if (
          asset.state !== "uploaded" ||
          !/(?:\.(exe|msi|dmg|pkg|zip|appimage|tar\.(gz|xz|zst)|deb|rpm)|^HYPEWave-linux-(?:x86_64|aarch64))$/i.test(
            asset.name
          )
        )
          continue
        files.push({ tag: release.tag_name, file: asset.name, downloads: asset.download_count })
      }
    }
    if (releases.length < 100) break
  }
  return { files, total: files.reduce((total, file) => total + file.downloads, 0) }
}
