# **1. Confirmed public implementations**

These have identifiable public repositories or implementations.

Code available

| Research                              | Repository                                                                                 | What is available                                                                   |
| ------------------------------------- | ------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------- |
| **PolyG**                             | [Liu-rj/PolyG](https://github.com/Liu-rj/PolyG?utm_source=chatgpt.com)                     | Full implementation, PolyBench datasets, Neo4j integration, evaluation scripts      |
| **GSR**                               | [hwy9855/GSR](https://github.com/hwy9855/GSR?utm_source=chatgpt.com)                       | 220M–3B subgraph retrievers, trained models, inference and evaluation               |
| **RAGU**                              | [RaguTeam/RAGU](https://github.com/RaguTeam/RAGU?utm_source=chatgpt.com)                   | Modular GraphRAG engine, extraction, consolidation, retrieval and model integration |
| **BYOKG-RAG**                         | [AWS GraphRAG Toolkit](https://github.com/awslabs/graphrag-toolkit?utm_source=chatgpt.com) | Multi-strategy retrieval, graph linking, path retrieval and query execution         |
| **G-Retriever**                       | [XiaoxinHe/G-Retriever](https://github.com/XiaoxinHe/G-Retriever?utm_source=chatgpt.com)   | PCST subgraph retrieval, graph encoding, training and evaluation                    |
| **GraphTrace**                        | [AnnaO8/kg-llm-ir](https://github.com/AnnaO8/kg-llm-ir?utm_source=chatgpt.com)             | Modular retrieval, path finding, decomposition and ranking                          |
| **Microsoft GraphRAG / FastGraphRAG** | [microsoft/graphrag](https://github.com/microsoft/graphrag?utm_source=chatgpt.com)         | Standard and FastGraphRAG indexing implementations                                  |

Sources confirm the official PolyG implementation and benchmark, GSR's trained models and inference code, RAGU's MIT-licensed framework, and the BYOKG-RAG implementation in AWS's toolkit.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+6



A couple of details:

- **PolyG** is especially useful because it includes PolyBench, the four question-pattern categories, and nested questions. It uses LLM-generated Cypher, so replacing its classifier and query-generation stages with smaller decision models would be an interesting experiment.
- **GSR** includes trained models, rather than just a research prototype. Its 220M retriever is particularly worth examining.
- **BYOKG-RAG** is an existing multi-strategy framework, but it relies substantially on LLM-generated graph artifacts.
- **FastGraphRAG** is a method within Microsoft's GraphRAG repository, not a separate project.

# **2. Code or implementation status needs qualification**

| Research                                        | Status                                                                    | Link / explanation                                                                                                                                               |
| ----------------------------------------------- | ------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **GRIEVER** (not GRIEVER as a separate acronym) | Not independently verified                                                | [EMNLP paper](https://aclanthology.org/2025.emnlp-industry.174/?utm_source=chatgpt.com)                                                                          |
| **EA-GraphRAG**                                 | No public research implementation verified                                | [Unofficial related implementation](https://github.com/llmnjust-afk/KDD2027_KG?utm_source=chatgpt.com)                                                           |
| **RAP-RAG**                                     | No official repository verified                                           | [Paper](https://www.mdpi.com/2079-9292/14/21/4269?utm_source=chatgpt.com)                                                                                        |
| **GraphRAG Zero**                               | Product implementation available; standalone research source not verified | [Microsoft Research](https://www.microsoft.com/en-us/research/story/the-evolution-of-graphrag-advancing-systems-and-evaluation-together/?utm_source=chatgpt.com) |
| **Efficient Knowledge Graph Construction**      | No official repository verified                                           | [Paper](https://arxiv.org/abs/2507.03226?utm_source=chatgpt.com)                                                                                                 |
| **GLM-RAG**                                     | Paper identifies a code repository                                        | [Aleph-Alpha GLM-RAG](https://github.com/Aleph-Alpha-Research/glm-rag-open?utm_source=chatgpt.com)                                                               |

For GRIEVER, the paper is public, but I could not establish a corresponding official code repository. The EA-GraphRAG link is an unrelated later experimental implementation, not the authors' implementation. GraphRAG Zero is available through Microsoft's product offering and related deployments, but that does not establish that its complete implementation is open source.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+4



# **3. What I would actually download and examine first**

For your Rust co-evolution framework, I would prioritize these five:

[Full article: Integrated knowledge graph construction framework for places-of-interest retrieval using a property graph database](https://images.openai.com/static-rsc-4/_FMcBHuh1esNaGq8kJViN4qH3uREHJqz9DIrOHFjCVwnnQIql8rm7nE-swPX_50TEAcXt5w-fDiCR8DnkzQAjnZi8d8n2rbgoVKiHYnxVl65ufQmfJ2ioOlXvYiok125soE7UF21gyetTAKkZJ7BC469utUbne8lqNv42lJJ_V4?purpose=inline)

**1. PolyG**

Decision architecture

Study its query taxonomy, decomposition and strategy selection.

[Source code](https://github.com/Liu-rj/PolyG?utm_source=chatgpt.com)

[A Stepwise-Enhanced Reasoning Framework for Large Language Models Based on External Subgraph Generation | alphaXiv](https://images.openai.com/static-rsc-4/97cC--miEG6EpQ6zivxUBuUnni4IUEk_qtf9H3iASaI5lm4nv5k7wH1aNGqrG1Xu15dSeLXr2bWCzCtUZt6JTgAdkiLVJ0nI6sm4tA6tGFa--nE51Zi_Q5lJ2SuJD_z55WNrOupSQ6kUHmzcI6hHK0zwrV7ipnQAo-BFyngQkzM?purpose=inline)

**2. GSR**

Small-model retrieval

Study relation-token generation and the 220M retriever.

[Source code](https://github.com/hwy9855/GSR?utm_source=chatgpt.com)

[Medium](https://images.openai.com/static-rsc-4/9LovId6IPxqEzAKoE6PnRFjNXv9GIrlOYIDt6F5uMTk-RyYhz8dCc445AXUppV_q3HndamK822jDIIuZkVvl-L-bCJQckxUJccVaYIu4mBknEMbdM5AJPKnl3WuoXpM3fjQy_teWtqI1qnnX44S6env5ForWwj2kBJRzUhmmrNs?purpose=inline)

**3. RAGU**

Compact-model GraphRAG

Study typed extraction, deduplication and modular retrieval.

[Source code](https://github.com/RaguTeam/RAGU?utm_source=chatgpt.com)

[Chat with Your Graph. G-Retriever: Retrieval-Augmented… | by Xiaoxin He | Medium](https://images.openai.com/static-rsc-4/oJ7XxZVFxiqJ9g1OYtVLU69bQ6VnymmdCB-pV0TkGVm7wTIgz6UWjtLSzZjG4d95v-sxum-CMnDQOinsrwe_uGjFQxQsDW_1xeMoewv0oWIsIgkMniNcB92PJJAwNzq__WZpiu7W0NPUx3FYHdSkMa2VA15jKMGS6UOyJrUwVUU?purpose=inline)

**4. G-Retriever**

Graph optimization

Study PCST and query-relevant subgraph selection.

[Source code](https://github.com/XiaoxinHe/G-Retriever?utm_source=chatgpt.com)

[Exploring RAG and GraphRAG: Understanding when and how to use both | Weaviate](https://images.openai.com/static-rsc-4/yvouA4DOWjV1PlxGbehf47AkCKSZD5gCJMNkFo2rK0bRHEB3OmJvPZ58OYxBNKkHUaRvxcagbC0YEIAu6ScUeB0TDiwG65x-nRA9CRRGPUa8Lan1-r3-EbIqP98TpVZ1ZIkNGw--3wHguYpcYxntpRwxetKYfwThxis4gUTZsHk?purpose=inline)

**5. Microsoft GraphRAG**

Low-LLM indexing

Study FastGraphRAG and its alternative indexing pipeline.

[Source code](https://github.com/microsoft/graphrag?utm_source=chatgpt.com)

**My recommendation:** start by comparing PolyG and GSR. They represent two complementary approaches:

- PolyG learns/uses a strategy for *which graph operation to perform*.
- GSR learns *which relation sequence or subgraph to retrieve*.

Combining those ideas could give you a small decision model that chooses the operation and a specialized retriever that identifies the relevant graph structure, with Rust executing and verifying the result deterministically.
