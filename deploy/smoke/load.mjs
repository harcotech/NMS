// Lama pencarian log lewat API; dijalankan oleh load.sh.
const { BASE, ADMIN_PASSWORD } = process.env
const api = `${BASE}/api/v1`
let login
// Batas percobaan login dari langkah sebelumnya berlaku satu menit.
for (let i = 0; i < 15; i++) {
  login = await fetch(`${api}/auth/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: 'smoke', password: ADMIN_PASSWORD }),
  })
  if (login.ok) break
  await new Promise((done) => setTimeout(done, 5000))
}
if (!login.ok) throw new Error(`login: ${login.status}`)
const headers = { authorization: `Bearer ${(await login.json()).access_token}` }
for (const query of ['', '?severity=3', '?q=ether17', '?q=c4ca4238a0b9', '?q=tidakadasamasekali', '?severity=3&q=ether17']) {
  const times = []
  let last
  for (let i = 0; i < 5; i++) {
    const start = performance.now()
    last = await fetch(`${api}/logs${query}`, { headers })
    await last.arrayBuffer()
    times.push(Math.round(performance.now() - start))
  }
  console.log(`GET /logs${query} -> ${last.status}, ms: ${times.join(' ')}`)
}
