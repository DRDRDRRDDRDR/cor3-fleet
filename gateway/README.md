# 网关

网关是现成的 [LiteLLM](https://docs.litellm.ai/)，不是本项目自己写的。它负责四件事：

| 职责 | 在哪配 |
|---|---|
| 模型白名单（只允许 `deepseek-v4-1-flash`、`glm-5-3`） | `config.yaml` 的 `model_list` |
| 上游地址与密钥 | `config.yaml` 的 `litellm_params` + `.env` |
| 每日预算（默认 2 美元） | `config.yaml` 的 `litellm_settings.max_budget` |
| 速率与上下文上限 | `model_info.max_input_tokens`、`litellm_params.rpm` |

服务器程序只认一个 OpenAI 兼容地址，不实现任何网关逻辑：

```
COR3_GATEWAY_URL=http://127.0.0.1:4000/v1
COR3_GATEWAY_TOKEN=与 master_key 相同
COR3_MODEL=deepseek-v4-1-flash
```

## 启动

```bash
cd gateway
cp .env.example .env     # 填上游地址、密钥、master key
docker compose up -d
curl -s http://127.0.0.1:4000/v1/models -H "Authorization: Bearer $COR3_GATEWAY_MASTER_KEY"
```

## 要加模型

在 `model_list` 里加一条，然后 `docker compose restart litellm`。服务器端不需要改代码，总管只是在 `COR3_MODEL` 里指定名字。

## 为什么不用自研网关

自研网关要重新实现白名单、预算、速率、重试、多上游切换，这些 LiteLLM 已经做过并被大量部署验证。自己写只会多一处要维护的代码，而且容易在某次改动里把预算限制写漏。
