# Install Nodeye Server

Start with the [Docker Compose quick start](../README.md#quick-start). The web console, REST API, WebSockets, and agent gRPC gateway share one port. Keep `/var/lib/nodeye` on a persistent volume.

## First setup

Open `http://<server-ip>:4100` after starting the Compose service. On the server itself, use `http://localhost:4100`. The first visitor can create the operator account, so complete setup on a trusted network.

## Connect Linux hosts

Open **Servers → Add server**, enter a name, and select **Save** to activate the token. Run the generated [Nodeye Agent](https://github.com/denbby25/nodeye-agent) command on the host you want to monitor. The agent initiates the connection to Nodeye Server.

A host-networked agent running on the same Linux host as the server can use `http://127.0.0.1:4100` when the server publishes that port. For agents on other hosts, set a reachable address in **Settings → Connections → Server URL** before generating their commands. Use a separate enrollment for every host.

## HTTPS

After completing setup, add the following environment and TLS mount to the quick-start `server` service and replace its port mapping. Use a full certificate chain trusted by your browsers and agents. The container runs as UID 65532 and needs read access to both files.

```yaml
    environment:
      NODEYE_SERVER_INSECURE_LOCAL: "false"
      NODEYE_SERVER_TLS_CERT: /run/nodeye-tls/fullchain.pem
      NODEYE_SERVER_TLS_KEY: /run/nodeye-tls/privkey.pem
    ports:
      - "443:4100"
    volumes:
      - nodeye-data:/var/lib/nodeye
      - /path/to/certificates:/run/nodeye-tls:ro
```

Use a directory containing the actual certificate and key files or mount their resolved targets. Certificate managers often use symlinks that point outside the visible directory. Restart the server after replacing a certificate so it loads the new files.

If the agent runs in the same Compose project, change `NODEYE_AGENT_SERVER_URL` to the HTTPS origin used by the server.

For a source checkout, [compose.yaml](../compose.yaml) builds locally and [compose.tls.yaml](../compose.tls.yaml) provides the TLS override for the `nodeye-server` service. Copy [`.env.example`](../.env.example) to `.env`, set `NODEYE_SERVER_TLS_DIR` to the certificate directory, then run `docker compose -f compose.yaml -f compose.tls.yaml up --build -d`. The override publishes HTTPS on port `443` by default. See [configuration](configuration.md) for the remaining variables.

## Backup and upgrades

Stop the server and back up the volume before upgrading so the system and metrics files are copied from the same stopped instance. The system database contains credentials and the installation signing key. Protect the backup as you would the original volume.

For an image-based installation, update the image tag in `compose.yaml` if you use a numbered release, then run these commands.

```sh
docker compose pull
docker compose up -d
```

The service applies pending migrations when it starts. Use the same volume across upgrades and run only one server against it. For a restore, stop the service and restore both databases from the same backup before starting it again. `docker compose down -v` permanently deletes the Compose-managed volume.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| First visit shows sign-in | The volume already contains an operator account. Sign in with the existing password. |
| Certificate or key cannot be read | Verify file permissions for UID 65532 and confirm both paths resolve inside the container. |
| Browser connects but agent cannot | Check the agent's reachable URL and token. Verify HTTP/2 support if a proxy sits between the agent and the server. |
| Database is locked | Check whether a second server is using the same files. |
