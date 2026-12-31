# Topologies

| File | Application | Links |
|---|---|---|
| `online-boutique.yaml` | [Online Boutique](https://github.com/GoogleCloudPlatform/microservices-demo) (Apache-2.0) | 15 |
| `sock-shop.yaml` | [Sock Shop](https://github.com/microservices-demo/microservices-demo) (Apache-2.0) | 15 |
| `train-ticket.yaml` | [Train Ticket](https://github.com/FudanSELab/train-ticket) (Apache-2.0) | 96 |
| `train-ticket-rcabench.yaml` | another version of Train Ticket | 62 |

The links of `sock-shop.yaml` were written from the source code and the deployment files of the
application. `online-boutique.yaml` and `train-ticket.yaml` are derived from the traces in *RCAEval: A Benchmark for Root
Cause Analysis of Microservice Systems* by Luan Pham, <https://doi.org/10.5281/zenodo.14590730>,
which is licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes: the
calls between services were extracted from the traces of 43 recordings, and links were added as
described in the [README of the crate](../README.md#recorded-applications). They contain no other
data of the recordings. The author of RCAEval does not endorse this project.

`train-ticket-rcabench.yaml` is derived from the traces in RCABench, the dataset of *Rethinking the
Evaluation of Microservice RCA with a Fault Propagation-Aware Benchmark* by Aoyang Fang, Songhan
Zhang, Yifan Yang, Haotong Wu, Junjielong Xu, Xuyang Wang, Rui Wang, Manyi Wang, Qisheng Lu and
Pinjia He, <https://doi.org/10.5281/zenodo.17105974>, which is licensed under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes: the calls between two services
in the first three minutes of 430 recordings were extracted. The program that sends the test
requests was excluded. The file contains no other data of the recordings. The authors of RCABench do
not endorse this project.
