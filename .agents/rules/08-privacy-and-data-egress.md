# Privacy & Outbound Network Policy

Asyar Light keeps everything on the device. The only network traffic is reading public
exchange rates:

| Endpoint                                            | Purpose       | When                                                                |
| --------------------------------------------------- | ------------- | ------------------------------------------------------------------- |
| `https://api.exchangerate-api.com/v4/latest/USD`    | Fiat rates    | At startup when the cache is older than 6 hours, or on "Update now" |
| `https://api.coingecko.com/api/v3/simple/price?...` | Crypto prices | Same request cycle, best effort                                     |

Rules:

1. Requests carry no user data: no query text, app names, usage, or identifiers. The User-Agent is only `AsyarLight/<version>`.
2. Never add another endpoint, telemetry, crash reporting, or update check without the user's explicit request.
3. Usage history (`usage.json`) and settings stay in the local profile folder.
