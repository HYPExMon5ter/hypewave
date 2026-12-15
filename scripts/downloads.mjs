import { releaseDownloads } from "../analytics/downloads.mjs"
const data = await releaseDownloads(process.argv[2] ?? "HYPExMon5ter/hypewave")
console.table(data.files)
console.log("Release asset downloads (including repeats): " + data.total)
