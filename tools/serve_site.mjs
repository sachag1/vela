// Sert le site en local, comme Vercel (cleanUrls, 404) et avec les requêtes
// partielles dont la vidéo a besoin : node tools/serve_site.mjs [port]
// Les en-têtes sont ceux de site/vercel.json ; « --cache » garde aussi les
// durées de cache (sans lui, chaque rechargement relit les fichiers).
import { createReadStream, existsSync, readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../site", import.meta.url)));
const types = { ".html": "text/html; charset=utf-8", ".css": "text/css; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".json": "application/json; charset=utf-8", ".txt": "text/plain; charset=utf-8", ".xml": "application/xml; charset=utf-8", ".ttf": "font/ttf", ".woff2": "font/woff2", ".png": "image/png", ".jpg": "image/jpeg", ".webp": "image/webp", ".mp4": "video/mp4", ".webm": "video/webm" };
const cache = process.argv.includes("--cache");
const rules = JSON.parse(readFileSync(join(root, "vercel.json"), "utf8")).headers
  .map(({ source, headers }) => [new RegExp(`^${source}$`), headers]);
function configured(path) {
  const headers = {};
  for (const [source, list] of rules) {
    if (source.test(path)) for (const { key, value } of list) headers[key] = value;
  }
  // (en local il n'y a pas de https vers quoi monter)
  headers["Content-Security-Policy"] = headers["Content-Security-Policy"].replace("; upgrade-insecure-requests", "");
  if (!cache) headers["Cache-Control"] = "no-store";
  return headers;
}
const isFile = (path) => existsSync(path) && statSync(path).isFile();

createServer((request, response) => {
  const path = decodeURIComponent(new URL(request.url, "http://x").pathname);
  let file = normalize(join(root, path === "/" ? "index.html" : path));
  if (!extname(file)) file += ".html";
  const found = file.startsWith(root) && isFile(file);
  if (!found) file = join(root, "404.html");
  const size = statSync(file).size;
  const headers = { "Content-Type": types[extname(file)] ?? "application/octet-stream", ...configured(path), "Accept-Ranges": "bytes" };
  // (comme chez l'hébergeur : un fichier inchangé n'est pas renvoyé)
  headers.ETag = `"${size}-${statSync(file).mtimeMs}"`;
  if (cache && found && request.headers["if-none-match"] === headers.ETag) {
    response.writeHead(304, headers).end();
    return;
  }
  const range = found && /^bytes=(\d+)-(\d*)$/.exec(request.headers.range ?? "");
  if (range && Number(range[1]) < size) {
    const start = Number(range[1]);
    const end = Math.min(size - 1, range[2] ? Number(range[2]) : size - 1);
    response.writeHead(206, { ...headers, "Content-Range": `bytes ${start}-${end}/${size}`, "Content-Length": end - start + 1 });
    createReadStream(file, { start, end }).pipe(response);
  } else {
    response.writeHead(found ? 200 : 404, { ...headers, "Content-Length": size });
    createReadStream(file).pipe(response);
  }
}).listen(Number(process.argv[2]) || 5199, "127.0.0.1");
