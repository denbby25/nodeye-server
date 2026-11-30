ALTER TABLE local_instance ADD COLUMN favorite_docker_agent_id TEXT REFERENCES agent(id) ON DELETE SET NULL;
