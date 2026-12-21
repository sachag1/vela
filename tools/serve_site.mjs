// Sert le site en local, comme Vercel (cleanUrls, 404) et avec les requêtes
// partielles dont la vidéo a besoin : node tools/serve_site.mjs [port]
import { createReadStream, existsSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../site", import.meta.url)));
const types = { ".html": "text/html; charset=utf-8", ".css": "text/css; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".json": "application/json; charset=utf-8", ".txt": "text/plain; charset=utf-8", ".ttf": "font/ttf", ".png": "image/png", ".jpg": "image/jpeg", ".webp": "image/webp", ".mp4": "video/mp4", ".webm": "video/webm" };
const isFile = (path) => existsSync(path) && statSync(path).isFile();

createServer((request, response) => {
  const path = decodeURIComponent(new URL(request.url, "http://x").pathname);
  let file = normalize(join(root, path === "/" ? "index.html" : path));
  if (!extname(file)) file += ".html";
  const found = file.startsWith(root) && isFile(file);
  if (!found) file = join(root, "404.html");
  const size = statSync(file).size;
  const headers = { "Content-Type": types[extname(file)] ?? "application/octet-stream", "Cache-Control": "no-store", "Accept-Ranges": "bytes" };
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
