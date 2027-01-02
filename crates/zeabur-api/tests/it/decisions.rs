//! What the server answers to a plan: apply it at once or ask, the name to type, and the changes
//! that take it back.

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::{Value, json};
    use zeabur_kube::ServedResource;
    use zeabur_kube::memory::MemoryCluster;

    use crate::common::{app, send};
    use crate::namespace::tests::cluster_with_platform;
    use crate::support::planned_and_applied;
    use crate::volume_restores::tests as disks;
    use crate::writes::tests::{cluster, with_flags, with_mongodb, with_postgres};

    async fn plan(cluster: &MemoryCluster, changes: &Value) -> Value {
        let path = "/api/v1/projects/shop/plan";
        let body = json!({"changes": changes});
        let (status, planned) = send(&app(cluster), "POST", path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{planned}");
        planned
    }

    async fn decision(cluster: &MemoryCluster, changes: &Value) -> Value {
        plan(cluster, changes).await["decision"].clone()
    }

    fn reasons(decision: &Value) -> Vec<&str> {
        let reasons = decision["reasons"].as_array().unwrap();
        reasons
            .iter()
            .map(|r| r["reason"].as_str().unwrap())
            .collect()
    }

    fn resource(group: &str, version: &str, resource: &str) -> Value {
        json!({"group": group, "version": version, "resource": resource})
    }

    fn web() -> Value {
        json!({"kind": "Deployment", "name": "web"})
    }

    fn delete_web(with: &Value) -> Value {
        json!([{"op": "delete", "name": "web", "owned": true, "with": with,
            "resource": resource("apps", "v1", "deployments")}])
    }

    fn delete_disk(name: &str) -> Value {
        json!([{"op": "delete", "name": name, "resource": resource("", "v1", "persistentvolumeclaims")}])
    }

    /// web mounts the disk data.
    fn with_disk(cluster: &MemoryCluster) {
        cluster.update(|s| {
            let objects = s.objects.get_mut("shop").unwrap();
            let web = &mut objects.deployments[0];
            web.metadata.uid = Some("u-web".to_owned());
            web.metadata.resource_version = Some("3".to_owned());
            let pod = web.spec.as_mut().unwrap().template.spec.as_mut().unwrap();
            pod.volumes = serde_json::from_value(json!([{"name": "data",
                "persistentVolumeClaim": {"claimName": "data"}}]))
            .unwrap();
            pod.containers[0].volume_mounts =
                serde_json::from_value(json!([{"name": "data", "mountPath": "/data"}])).unwrap();
            objects.persistent_volume_claims[0]
                .metadata
                .resource_version = Some("4".to_owned());
        });
    }

    /// The image of web now.
    fn image(cluster: &MemoryCluster) -> String {
        cluster
            .inspect(|s| {
                let web = &s.objects["shop"].deployments[0];
                let pod = web.spec.as_ref().unwrap().template.spec.as_ref().unwrap();
                pod.containers[0].image.clone().unwrap()
            })
            .unwrap()
    }

    #[tokio::test]
    async fn a_name_is_typed_only_when_data_goes() {
        let cluster = disks::with_snapshot();
        with_disk(&cluster);
        let disk = json!([{"kind": "PersistentVolumeClaim", "name": "data"}]);
        let keeps = decision(&cluster, &delete_web(&json!([]))).await;
        assert_eq!(keeps["answer"], "ask");
        assert_eq!(keeps["typeName"], Value::Null, "{keeps}");
        let takes = decision(&cluster, &delete_web(&disk)).await;
        assert_eq!(takes["typeName"], "data", "{takes}");
        let alone = decision(&cluster, &delete_disk("data")).await;
        assert_eq!(alone["typeName"], "data", "{alone}");
    }

    #[tokio::test]
    async fn a_database_and_a_project_are_named_and_a_config_is_not() {
        let cluster = cluster();
        with_mongodb(&cluster, &json!([]));
        with_flags(&cluster);
        let mongo = json!([{"op": "delete", "name": "mongo", "owned": true,
            "resource": resource("psmdb.percona.com", "v1", "perconaservermongodbs")}]);
        assert_eq!(decision(&cluster, &mongo).await["typeName"], "mongo");
        let flags = json!([{"op": "delete", "name": "flags",
            "resource": resource("", "v1", "configmaps")}]);
        let flags = decision(&cluster, &flags).await;
        assert_eq!(flags["answer"], "ask");
        assert_eq!(flags["typeName"], Value::Null, "{flags}");
        let project = decision(&cluster, &json!([{"op": "deleteProject"}])).await;
        assert_eq!(project["typeName"], "shop", "{project}");
        assert_eq!(project["undo"], Value::Null, "{project}");
    }

    #[tokio::test]
    async fn a_deleted_database_names_the_services_that_use_it() {
        let cluster = cluster();
        with_mongodb(&cluster, &json!([]));
        cluster.update(|s| {
            let web = &mut s.objects.get_mut("shop").unwrap().deployments[0];
            let pod = web.spec.as_mut().unwrap().template.spec.as_mut().unwrap();
            pod.containers[0].env = serde_json::from_value(json!([{"name": "MONGO_URL",
                "value": "mongodb://mongo-rs0.shop.svc.cluster.local:27017/app"}]))
            .unwrap();
        });
        let mongo = json!([{"op": "delete", "name": "mongo", "owned": true,
            "resource": resource("psmdb.percona.com", "v1", "perconaservermongodbs")}]);
        let read = decision(&cluster, &mongo).await;
        assert_eq!(read["deletion"]["affected"], json!([web()]), "{read}");
        let both = json!([mongo[0], delete_web(&json!([]))[0]]);
        let read = decision(&cluster, &both).await;
        assert_eq!(read["deletion"]["affected"], json!([]), "{read}");
    }

    /// The disk shows with its size and backup also while it is only offered.
    #[tokio::test]
    async fn a_backup_that_did_not_read_is_not_no_backup() {
        let last = async |cluster: &MemoryCluster, changes: &Value| {
            let decision = decision(cluster, changes).await;
            let disk = decision["deletion"]["data"][0].clone();
            assert_eq!(disk["size"], "5Gi", "{decision}");
            disk["lastBackup"].clone()
        };
        let stored = disks::with_snapshot();
        with_disk(&stored);
        let found = json!({"type": "restorable", "at": "2026-10-24T03:00:00Z"});
        assert_eq!(last(&stored, &delete_web(&json!([]))).await, found);

        let never = disks::k8up(Vec::new());
        with_disk(&never);
        assert_eq!(
            last(&never, &delete_disk("data")).await,
            json!({"type": "none"})
        );
        never.update(|s| {
            s.forbidden_resources.insert("snapshots.k8up.io".to_owned());
            s.forbidden_in_namespaces
                .insert("snapshots.k8up.io".to_owned());
        });
        assert_eq!(
            last(&never, &delete_disk("data")).await,
            json!({"type": "unread"})
        );
    }

    #[tokio::test]
    async fn an_undo_restores_the_earlier_value_and_keeps_what_changed_since() {
        let cluster = cluster();
        with_flags(&cluster);
        let app = app(&cluster);
        let before = image(&cluster);
        let change = json!([{"op": "image", "workload": web(), "container": "app",
            "image": "example/app:2"}]);
        let applied = planned_and_applied(&app, "shop", change).await;
        assert_eq!(applied["decision"]["answer"], "apply", "{applied}");
        assert_eq!(image(&cluster), "example/app:2");
        let scale = json!([{"op": "scale", "workload": web(), "replicas": 3}]);
        planned_and_applied(&app, "shop", scale).await;

        let undo = applied["decision"]["undo"].clone();
        let undone = planned_and_applied(&app, "shop", undo).await;
        assert_eq!(undone["decision"]["answer"], "apply", "{undone}");
        assert_eq!(image(&cluster), before);
        let replicas = cluster
            .inspect(|s| {
                s.objects["shop"].deployments[0]
                    .spec
                    .as_ref()
                    .unwrap()
                    .replicas
            })
            .unwrap();
        assert_eq!(replicas, Some(3));
    }

    #[tokio::test]
    async fn a_deleted_config_comes_back_with_its_values() {
        let cluster = cluster();
        with_flags(&cluster);
        let app = app(&cluster);
        let delete = json!([{"op": "delete", "name": "flags",
            "resource": resource("", "v1", "configmaps")}]);
        let deleted = planned_and_applied(&app, "shop", delete).await;
        planned_and_applied(&app, "shop", deleted["decision"]["undo"].clone()).await;
        let data = cluster
            .inspect(|s| s.objects["shop"].config_maps[0].data.clone().unwrap())
            .unwrap();
        assert_eq!(data["beta"], "on");
    }

    /// The old value of a Secret is not kept, so neither the change nor its undo may hold it.
    #[tokio::test]
    async fn a_secret_value_has_no_undo() {
        let cluster = cluster();
        let app = app(&cluster);
        let create = json!([{"op": "create", "object": {"apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "keys"}, "stringData": {"TOKEN": "0ld-value"}}}]);
        planned_and_applied(&app, "shop", create).await;
        let set = json!([{"op": "data", "kind": "Secret", "name": "keys",
            "changes": [{"op": "set", "key": "TOKEN", "value": "n3w-value"}]}]);
        let decision = plan(&cluster, &set).await["decision"].clone();
        assert_eq!(decision["answer"], "apply", "{decision}");
        assert_eq!(decision["undo"], Value::Null, "{decision}");
    }

    #[tokio::test]
    async fn a_restart_has_no_undo() {
        let cluster = cluster();
        let decision = decision(&cluster, &json!([{"op": "restart", "workload": web()}])).await;
        assert_eq!(decision["undo"], Value::Null, "{decision}");
    }

    /// A hostname that leaves one route for another keeps working.
    #[tokio::test]
    async fn a_new_hostname_opens_and_a_removed_one_closes() {
        let cluster = cluster();
        let ingress = |name: &str, host: &str| {
            json!({"apiVersion": "networking.k8s.io/v1", "kind": "Ingress",
                "metadata": {"name": name, "namespace": "shop", "uid": format!("u-{name}"),
                    "resourceVersion": "5"},
                "spec": {"rules": [{"host": host, "http": {"paths": [{"path": "/",
                    "pathType": "Prefix", "backend": {"service": {"name": "web",
                        "port": {"number": 80}}}}]}}]}})
        };
        let create = json!([{"op": "create", "object": ingress("new", "a.test")}]);
        let opens = decision(&cluster, &create).await;
        assert_eq!(reasons(&opens), ["makesPublic"]);
        assert_eq!(opens["undo"][0]["op"], "delete", "{opens}");
        cluster.update(|s| {
            let objects = s.objects.get_mut("shop").unwrap();
            objects
                .ingresses
                .push(serde_json::from_value(ingress("old", "a.test")).unwrap());
        });
        let delete = json!({"op": "delete", "name": "old",
            "resource": resource("networking.k8s.io", "v1", "ingresses")});
        let closes = decision(&cluster, &json!([delete])).await;
        assert_eq!(reasons(&closes), ["deletes", "removesDomain"]);
    }

    /// The form that opens the port says so; the warning that comes with every port adds no
    /// second question.
    #[tokio::test]
    async fn an_open_port_is_one_reason() {
        let cluster = cluster();
        let service = json!([{"op": "create", "object": {"apiVersion": "v1", "kind": "Service",
            "metadata": {"name": "web"},
            "spec": {"selector": {"app": "web"}, "ports": [{"port": 8080}]}}}]);
        planned_and_applied(&app(&cluster), "shop", service).await;
        let opens = decision(
            &cluster,
            &json!([{"op": "publicPort", "workload": web(), "service": "web", "port": 8080,
                "protocol": "TCP"}]),
        )
        .await;
        assert_eq!(reasons(&opens), ["opensPort"]);
    }

    /// A restore into a new disk loses nothing; one into a disk that is there does.
    #[tokio::test]
    async fn a_restore_over_a_disk_asks() {
        let cluster = cluster();
        cluster.update(|s| {
            s.served.push(ServedResource::readable(
                "k8up.io", "v1", "restores", "Restore", true,
            ));
        });
        let restore = json!({"op": "create", "object": {"apiVersion": "k8up.io/v1",
            "kind": "Restore", "metadata": {"name": "back"},
            "spec": {"snapshot": "abc", "restoreMethod": {"folder": {"claimName": "copy"}}}}});
        let claim = json!({"op": "create", "object": {"apiVersion": "v1",
            "kind": "PersistentVolumeClaim", "metadata": {"name": "copy"},
            "spec": {"accessModes": ["ReadWriteOnce"],
                "resources": {"requests": {"storage": "1Gi"}}}}});
        let fresh = decision(&cluster, &json!([claim, restore])).await;
        assert_eq!(fresh["answer"], "apply", "{fresh}");
        let over = decision(&cluster, &json!([restore])).await;
        assert_eq!(reasons(&over), ["losesData"]);
    }

    /// A rule that lets one service in also keeps the others out, unless the service is new.
    #[tokio::test]
    async fn a_rule_that_lets_one_in_keeps_others_out() {
        let cluster = cluster();
        let rule = |app: &str, from: &Value| {
            json!({"op": "create", "object": {"apiVersion": "networking.k8s.io/v1",
                "kind": "NetworkPolicy", "metadata": {"name": format!("only-{app}")},
                "spec": {"podSelector": {"matchLabels": {"app": app}}, "ingress": [from]}}})
        };
        let one = json!({"from": [{"podSelector": {"matchLabels": {"app": "api"}}}]});
        let shuts = decision(&cluster, &json!([rule("web", &one)])).await;
        assert_eq!(reasons(&shuts), ["isolates"]);
        let pods = json!({"metadata": {"labels": {"app": "new"}},
            "spec": {"containers": [{"name": "new", "image": "new:1"}]}});
        let new = json!({"op": "create", "object": {"apiVersion": "apps/v1",
            "kind": "Deployment", "metadata": {"name": "new"},
            "spec": {"selector": {"matchLabels": {"app": "new"}}, "template": pods}}});
        let made = decision(&cluster, &json!([new, rule("new", &one)])).await;
        assert_eq!(made["answer"], "apply", "{made}");
        // The new service does not stand for the one that is there.
        let both = decision(&cluster, &json!([new, rule("web", &one)])).await;
        assert_eq!(reasons(&both), ["isolates"]);
        cluster.update(|s| {
            let pod = json!({"metadata": {"name": "debug", "namespace": "shop",
                "labels": {"app": "debug"}}});
            s.objects.get_mut("shop").unwrap().pods = vec![serde_json::from_value(pod).unwrap()];
        });
        let alone = decision(&cluster, &json!([new, rule("debug", &one)])).await;
        assert_eq!(reasons(&alone), ["isolates"]);
    }

    /// Kubernetes adds up the rules of all policies, so one that lets more in asks too.
    #[tokio::test]
    async fn a_rule_that_lets_more_in_asks() {
        let cluster = cluster();
        let policy = |name: &str, from: &Value| {
            json!({"apiVersion": "networking.k8s.io/v1", "kind": "NetworkPolicy",
                "metadata": {"name": name},
                "spec": {"podSelector": {"matchLabels": {"app": "web"}},
                    "policyTypes": ["Ingress"], "ingress": [from]}})
        };
        let from = |apps: &[&str]| {
            let peers = apps
                .iter()
                .map(|app| json!({"podSelector": {"matchLabels": {"app": app}}}));
            json!({"from": peers.collect::<Vec<_>>()})
        };
        let create = json!([{"op": "create", "object": policy("open", &json!({}))}]);
        assert_eq!(reasons(&decision(&cluster, &create).await), ["opensAccess"]);
        let mut sends = policy("sends", &json!({}));
        sends["spec"] = json!({"podSelector": {}, "policyTypes": ["Egress"]});
        let create = json!([{"op": "create", "object": sends}]);
        assert_eq!(reasons(&decision(&cluster, &create).await), ["isolates"]);

        cluster.update(|s| {
            s.served.push(ServedResource::readable(
                "networking.k8s.io",
                "v1",
                "networkpolicies",
                "NetworkPolicy",
                true,
            ));
        });
        let only = json!([{"op": "create", "object": policy("only", &from(&["api"]))}]);
        planned_and_applied(&app(&cluster), "shop", only).await;
        let edit = |object: &Value| {
            json!([{"op": "edit", "name": "only", "yaml": object.to_string(), "generated": true,
                "resource": resource("networking.k8s.io", "v1", "networkpolicies")}])
        };
        let mut both = policy("only", &json!({}));
        both["spec"]["policyTypes"] = json!(["Ingress", "Egress"]);
        assert_eq!(
            reasons(&decision(&cluster, &edit(&both)).await),
            ["isolates"]
        );
        let wider = edit(&policy("only", &from(&["api", "worker"])));
        assert_eq!(reasons(&decision(&cluster, &wider).await), ["isolates"]);
        let mut elsewhere = policy("only", &from(&["api"]));
        elsewhere["spec"]["podSelector"] = json!({"matchLabels": {"app": "gone"}});
        let away = edit(&elsewhere);
        assert_eq!(reasons(&decision(&cluster, &away).await), ["isolates"]);
        let everyone = edit(&policy("only", &json!({})));
        assert_eq!(
            reasons(&decision(&cluster, &everyone).await),
            ["opensAccess"]
        );
        let mut labelled = policy("only", &from(&["api"]));
        labelled["metadata"]["labels"] = json!({"team": "a"});
        let same = decision(&cluster, &edit(&labelled)).await;
        assert_eq!(same["answer"], "apply", "{same}");
    }

    /// The pod that replaces a deleted one starts without the files of its container.
    #[tokio::test]
    async fn a_deleted_pod_asks_also_when_another_is_ready() {
        let cluster = cluster();
        cluster.update(|s| {
            let pod = |name: &str| {
                json!({"metadata": {"name": name, "namespace": "shop", "uid": format!("u-{name}"),
                    "resourceVersion": "5", "ownerReferences": [{"apiVersion": "apps/v1",
                        "kind": "ReplicaSet", "name": "web-1", "uid": "u-set", "controller": true}]},
                    "status": {"conditions": [{"type": "Ready", "status": "True"}]}})
            };
            s.objects.get_mut("shop").unwrap().pods =
                serde_json::from_value(json!([pod("web-1-a"), pod("web-1-b")])).unwrap();
        });
        let delete = json!([{"op": "delete", "name": "web-1-a",
            "resource": resource("", "v1", "pods")}]);
        assert_eq!(reasons(&decision(&cluster, &delete).await), ["deletes"]);
    }

    /// A pod on the server's network, or with a port of the server, is open there.
    #[tokio::test]
    async fn a_pod_on_the_servers_network_opens_a_port() {
        let cluster = cluster();
        let on_server = json!({"ports": [{"containerPort": 80, "hostPort": 80}]});
        for (pod, container, expected) in [
            (json!({}), json!({}), &[][..]),
            (json!({}), on_server.clone(), &["opensPort"]),
            (
                json!({"initContainers": [{"name": "first", "image": "new:1",
                    "restartPolicy": "Always", "ports": on_server["ports"]}]}),
                json!({}),
                &["opensPort"],
            ),
            (json!({"hostNetwork": true}), json!({}), &["opensPort"]),
        ] {
            let mut pod = pod;
            let mut container = container;
            container["name"] = json!("new");
            container["image"] = json!("new:1");
            pod["containers"] = json!([container]);
            let create = json!([{"op": "create", "object": {"apiVersion": "apps/v1",
                "kind": "Deployment", "metadata": {"name": "new"},
                "spec": {"selector": {"matchLabels": {"app": "new"}},
                    "template": {"metadata": {"labels": {"app": "new"}}, "spec": pod}}}}]);
            assert_eq!(
                reasons(&decision(&cluster, &create).await),
                expected,
                "{create}"
            );
        }
    }

    /// A password can be a middleware of another namespace, or what a route leaves to its
    /// controller.
    #[tokio::test]
    async fn a_limit_that_zeabur_did_not_write_opens_when_it_goes() {
        let cluster = with_a_route();
        cluster.update(|s| {
            for (group, version, plural, kind) in [
                ("networking.k8s.io", "v1", "ingresses", "Ingress"),
                ("gateway.networking.k8s.io", "v1", "httproutes", "HTTPRoute"),
            ] {
                s.served
                    .push(ServedResource::readable(group, version, plural, kind, true));
            }
        });
        let ingress = |middlewares: &str| {
            json!({"apiVersion": "networking.k8s.io/v1", "kind": "Ingress",
                "metadata": {"name": "own", "annotations":
                    {"traefik.ingress.kubernetes.io/router.middlewares": middlewares}},
                "spec": {"rules": [{"host": "own.test", "http": {"paths": [{"path": "/",
                    "pathType": "Prefix", "backend": {"service": {"name": "web",
                        "port": {"number": 80}}}}]}}]}})
        };
        let route = |filters: Value| {
            json!({"apiVersion": "gateway.networking.k8s.io/v1", "kind": "HTTPRoute",
                "metadata": {"name": "own"},
                "spec": {"hostnames": ["route.test"], "rules": [{"filters": filters,
                    "backendRefs": [{"name": "web", "port": 80}]}]}})
        };
        let middleware = |spec: Value| {
            json!({"apiVersion": "traefik.io/v1alpha1", "kind": "Middleware",
                "metadata": {"name": "own"}, "spec": spec})
        };
        for (plural, was, now, expected) in [
            (
                resource("networking.k8s.io", "v1", "ingresses"),
                ingress("auth-password@kubernetescrd"),
                ingress(""),
                "opensAccess",
            ),
            (
                resource("gateway.networking.k8s.io", "v1", "httproutes"),
                route(password()),
                route(json!([])),
                "opensAccess",
            ),
            (
                resource("traefik.io", "v1alpha1", "middlewares"),
                middleware(json!({"basicAuth": {"secret": "users"}})),
                middleware(json!({"errors": {"status": ["500"]}})),
                "limitsAccess",
            ),
        ] {
            let mut was = was;
            was["metadata"]["namespace"] = json!("shop");
            was["metadata"]["resourceVersion"] = json!("4");
            cluster.update(|s| s.dynamic.push(serde_json::from_value(was).unwrap()));
            let edit = json!([{"op": "edit", "resource": plural, "name": "own",
                "yaml": now.to_string(), "generated": true}]);
            let asked = decision(&cluster, &edit).await;
            assert!(reasons(&asked).contains(&expected), "{edit}: {asked}");
        }
    }

    /// A role that is given lets somebody do more.
    #[tokio::test]
    async fn a_role_that_is_given_asks() {
        let cluster = cluster();
        cluster.update(|s| {
            s.served.push(ServedResource::readable(
                "rbac.authorization.k8s.io",
                "v1",
                "rolebindings",
                "RoleBinding",
                true,
            ));
        });
        let create = json!([{"op": "create", "object": {
            "apiVersion": "rbac.authorization.k8s.io/v1", "kind": "RoleBinding",
            "metadata": {"name": "ada"},
            "roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": "ClusterRole",
                "name": "edit"},
            "subjects": [{"apiGroup": "rbac.authorization.k8s.io", "kind": "User",
                "name": "ada"}]}}]);
        assert_eq!(reasons(&decision(&cluster, &create).await), ["warning"]);
        // The name that Zeabur gives its own binding hides no other one.
        let mut builder = create;
        builder[0]["object"]["metadata"]["name"] = json!("zeabur-builder");
        assert_eq!(reasons(&decision(&cluster, &builder).await), ["warning"]);
    }

    /// The other container still has the disk, the one that is changed does not.
    #[tokio::test]
    async fn a_mount_that_one_of_two_containers_loses_asks() {
        let cluster = with_a_route();
        cluster.update(|s| {
            let web = &mut s.objects.get_mut("shop").unwrap().deployments[0];
            let spec = web.spec.as_mut().unwrap();
            spec.replicas = Some(3);
            let containers = &mut spec.template.spec.as_mut().unwrap().containers;
            let mut other = containers[0].clone();
            other.name = "other".to_owned();
            containers.push(other);
        });
        let remove = json!([{"op": "removeVolume", "workload": web(), "container": "other",
            "mountPath": "/data"}]);
        assert_eq!(reasons(&decision(&cluster, &remove).await), ["storage"]);
    }

    /// Deleting a Job or a restore does not take back what it did, and data that is gone does not
    /// come back with the earlier image.
    #[tokio::test]
    async fn work_that_is_done_and_data_that_is_gone_have_no_undo() {
        let cluster = cluster();
        cluster.update(|s| {
            s.served.push(ServedResource::readable(
                "k8up.io", "v1", "restores", "Restore", true,
            ));
            let web = &mut s.objects.get_mut("shop").unwrap().deployments[0];
            let pod = web.spec.as_mut().unwrap().template.spec.as_mut().unwrap();
            pod.containers[0].image = Some("postgres:17".to_owned());
        });
        let restore = json!({"op": "create", "object": {"apiVersion": "k8up.io/v1",
            "kind": "Restore", "metadata": {"name": "back"},
            "spec": {"snapshot": "abc", "restoreMethod": {"s3": {"bucket": "copies"}}}}});
        let job = json!({"op": "create", "object": {"apiVersion": "batch/v1", "kind": "Job",
            "metadata": {"name": "once"}, "spec": {"template": {"spec": {
                "restartPolicy": "Never", "containers": [{"name": "once", "image": "once:1"}]}}}}});
        let image = json!({"op": "image", "workload": web(), "image": "postgres:18"});
        for change in [restore, job, image] {
            let answer = decision(&cluster, &json!([change])).await;
            assert!(answer["undo"].is_null(), "{change}: {answer}");
        }
    }

    /// The deletion of one ConfigMap does not hide the key that another one loses.
    #[tokio::test]
    async fn a_deleted_object_does_not_hide_the_keys_of_another() {
        let cluster = cluster();
        with_flags(&cluster);
        cluster.update(|s| {
            let maps = &mut s.objects.get_mut("shop").unwrap().config_maps;
            let mut old = maps[0].clone();
            old.metadata.name = Some("old".to_owned());
            maps.push(old);
        });
        let delete = json!({"op": "delete", "name": "old",
            "resource": resource("", "v1", "configmaps")});
        let only = decision(&cluster, &json!([delete])).await;
        assert_eq!(reasons(&only), ["deletes"]);
        let key = json!({"op": "data", "kind": "ConfigMap", "name": "flags",
            "changes": [{"op": "remove", "key": "beta"}]});
        let both = decision(&cluster, &json!([delete, key])).await;
        assert_eq!(reasons(&both), ["deletes", "deletesKeys"]);
    }

    /// A run that is going is lost, so a task that replaces it asks; the first run does not.
    #[tokio::test]
    async fn a_run_that_replaces_another_asks() {
        let cluster = cluster();
        let task = json!({"metadata": {"name": "report", "namespace": "shop", "uid": "u-report",
                "resourceVersion": "4"},
            "spec": {"schedule": "@daily", "concurrencyPolicy": "Replace",
                "jobTemplate": {"spec": {"template": {"spec": {"restartPolicy": "Never",
                    "containers": [{"name": "report", "image": "report:1"}]}}}}}});
        let run = json!({"metadata": {"name": "report-1", "namespace": "shop", "uid": "u-run",
            "resourceVersion": "5", "ownerReferences": [{"apiVersion": "batch/v1",
                "kind": "CronJob", "name": "report", "uid": "u-report", "controller": true}]}});
        cluster.update(|s| {
            s.objects.get_mut("shop").unwrap().cron_jobs =
                vec![serde_json::from_value(task).unwrap()];
        });
        let now = json!([{"op": "runTask", "cronJob": "report"}]);
        assert_eq!(decision(&cluster, &now).await["answer"], "apply");
        cluster.update(|s| {
            s.objects.get_mut("shop").unwrap().jobs = vec![serde_json::from_value(run).unwrap()];
        });
        assert_eq!(reasons(&decision(&cluster, &now).await), ["deletes"]);
    }

    /// `plan` as changes that only name its objects, as an agent or an undo writes them.
    fn by_object(plan: &Value) -> Value {
        let changes = plan["objects"].as_array().unwrap().iter().map(|object| {
            let target = &object["target"];
            let (group, version) = target["apiVersion"]
                .as_str()
                .unwrap()
                .rsplit_once('/')
                .unwrap_or_else(|| ("", target["apiVersion"].as_str().unwrap()));
            let resource = resource(group, version, target["plural"].as_str().unwrap());
            let mut after = object["after"].clone();
            if target["kind"] == "Secret" && after.is_object() {
                after["data"] = json!({"users": "b3BzOng="});
            }
            match (object["before"].is_null(), after.is_null()) {
                (true, _) => json!({"op": "create", "object": after}),
                (_, true) => json!({"op": "delete", "resource": resource, "name": target["name"]}),
                _ => json!({"op": "edit", "resource": resource, "name": target["name"],
                    "yaml": after.to_string(), "generated": true}),
            }
        });
        changes.collect()
    }

    /// web with a disk, a Service and a route of its own.
    fn with_a_route() -> MemoryCluster {
        let cluster = cluster();
        with_postgres(&cluster);
        cluster.update(|s| {
            for (group, version, plural, kind) in [
                ("traefik.io", "v1alpha1", "middlewares", "Middleware"),
                (
                    "networking.k8s.io",
                    "v1",
                    "networkpolicies",
                    "NetworkPolicy",
                ),
            ] {
                s.served
                    .push(ServedResource::readable(group, version, plural, kind, true));
            }
            let objects = s.objects.get_mut("shop").unwrap();
            let web = &mut objects.deployments[0];
            web.metadata.uid = Some("u-web".to_owned());
            web.spec.as_mut().unwrap().replicas = Some(1);
            let pod = web.spec.as_mut().unwrap().template.spec.as_mut().unwrap();
            pod.volumes = serde_json::from_value(json!([{"name": "data",
                "persistentVolumeClaim": {"claimName": "data"}}]))
            .unwrap();
            pod.containers[0].volume_mounts =
                serde_json::from_value(json!([{"name": "data", "mountPath": "/data"}])).unwrap();
            let claim = |name: &str| {
                json!({"metadata": {"name": name, "namespace": "shop", "resourceVersion": "4"},
                    "spec": {"accessModes": ["ReadWriteOnce"]}})
            };
            objects.persistent_volume_claims =
                serde_json::from_value(json!([claim("data"), claim("copy")])).unwrap();
            objects.services = serde_json::from_value(json!([{
                "metadata": {"name": "web", "namespace": "shop", "uid": "u-service",
                    "resourceVersion": "4"},
                "spec": {"selector": {"app": "web"}, "ports": [{"port": 80}]}}]))
            .unwrap();
            objects.ingresses = serde_json::from_value(json!([{
                "metadata": {"name": "web", "namespace": "shop", "uid": "u-ingress",
                    "resourceVersion": "5"},
                "spec": {"ingressClassName": "traefik", "tls": [{"hosts": ["a.test"],
                    "secretName": "tls"}], "rules": [{"host": "a.test",
                    "http": {"paths": [{"path": "/", "pathType": "Prefix", "backend": {"service":
                        {"name": "web", "port": {"number": 80}}}}]}}]}}]))
            .unwrap();
        });
        cluster
    }

    /// The answer follows from what a plan does, not from how it was asked for: each setting, and
    /// the same objects written one by one, give the same reasons.
    #[tokio::test]
    async fn the_same_result_has_the_same_reasons_however_it_is_asked_for() {
        let cluster = with_a_route();
        let route = json!({"kind": "Ingress", "name": "web"});
        let port = |remove: bool| {
            json!({"op": "publicPort", "workload": web(), "service": "web", "port": 80,
                "protocol": "TCP", "remove": remove})
        };
        let password = |word: &str| {
            json!({"op": "basicAuth", "route": route, "user": {"username": "ops",
                "password": word}})
        };
        let allow = |enabled: bool, from: &[&str]| json!({"op": "ipAllow", "route": route, "enabled": enabled, "cidrs": from});
        let redirect = |to: Option<&str>| json!({"op": "redirect", "route": route, "hostname": "a.test", "to": to, "permanent": false});
        let page = |enabled: bool| json!({"op": "maintenance", "route": route, "hostname": "a.test", "enabled": enabled});
        let egress = |enabled: bool, to: &[&str]| json!({"op": "egressLimit", "workload": web(), "enabled": enabled, "cidrs": to});
        let steps: [(Value, &[&str]); 18] = [
            (port(false), &["opensPort"]),
            (port(true), &["closesPort"]),
            (password("correct horse"), &["limitsAccess"]),
            (password("battery staple"), &["limitsAccess"]),
            (
                json!({"op": "basicAuth", "route": route}),
                &["deletesKeys", "opensAccess"],
            ),
            (allow(true, &["192.0.2.0/24"]), &["limitsAccess"]),
            (allow(true, &["198.51.100.0/24"]), &["limitsAccess"]),
            (allow(false, &[]), &["opensAccess"]),
            (redirect(Some("b.test")), &["limitsAccess"]),
            (redirect(Some("c.test")), &["limitsAccess"]),
            (redirect(None), &[]),
            (json!({"op": "pageServer"}), &[]),
            (page(true), &["limitsAccess"]),
            (page(false), &[]),
            (egress(true, &["192.0.2.0/24"]), &["isolates"]),
            (egress(true, &["198.51.100.0/24"]), &["isolates"]),
            (egress(false, &[]), &[]),
            (
                json!({"op": "restartRoot", "name": "pg",
                "resource": resource("postgresql.cnpg.io", "v1", "clusters")}),
                &["interrupts"],
            ),
        ];
        let mounts: [(Value, &[&str]); 3] = [
            (
                json!({"op": "editMount", "workload": web(), "mountPath": "/data",
                "newMountPath": "/files"}),
                &["interrupts", "storage"],
            ),
            (
                json!({"op": "swapClaim", "workload": web(), "from": "data", "to": "copy"}),
                &["interrupts", "storage"],
            ),
            (
                json!({"op": "removeVolume", "workload": web(), "mountPath": "/files"}),
                &["interrupts", "storage"],
            ),
        ];
        for (change, expected) in steps.into_iter().chain(mounts) {
            let changes = json!([change]);
            let asked = plan(&cluster, &changes).await;
            let mut found = reasons(&asked["decision"]);
            found.sort_unstable();
            assert_eq!(found, expected, "{change}: {asked}");
            let objects = by_object(&asked);
            let written = decision(&cluster, &objects).await;
            // A deletion that was asked for by name is a question of its own, for the keys too.
            let mut found = reasons(&written);
            let mut expected = expected.to_vec();
            if found.contains(&"deletes") {
                found.retain(|reason| *reason != "deletes");
                expected.retain(|reason| *reason != "deletesKeys");
            }
            found.sort_unstable();
            assert_eq!(found, expected, "{change} as {objects}: {written}");
            planned_and_applied(&app(&cluster), "shop", changes).await;
        }
    }

    /// Zeabur cannot tell what an object of a kind it does not know does.
    #[tokio::test]
    async fn an_object_of_an_unknown_kind_asks() {
        let cluster = cluster();
        cluster.update(|s| {
            s.served.push(ServedResource::readable(
                "traefik.io",
                "v1alpha1",
                "ingressroutes",
                "IngressRoute",
                true,
            ));
        });
        let create = json!([{"op": "create", "object": {"apiVersion": "traefik.io/v1alpha1",
            "kind": "IngressRoute", "metadata": {"name": "web"}, "spec": {"routes": []}}}]);
        assert_eq!(reasons(&decision(&cluster, &create).await), ["warning"]);
    }

    /// A Service that the cluster shows to the internet opens a port, whoever writes it.
    #[tokio::test]
    async fn a_service_that_opens_a_port_asks() {
        let cluster = cluster();
        for (kind, expected) in [
            ("ClusterIP", &[][..]),
            ("NodePort", &["opensPort"]),
            ("LoadBalancer", &["opensPort"]),
        ] {
            let create = json!([{"op": "create", "object": {"apiVersion": "v1", "kind": "Service",
                "metadata": {"name": "open"}, "spec": {"type": kind, "selector": {"app": "web"},
                    "ports": [{"port": 8080}]}}}]);
            assert_eq!(
                reasons(&decision(&cluster, &create).await),
                expected,
                "{kind}"
            );
        }
    }

    /// What one object opens or limits does not hide the same of another object.
    #[tokio::test]
    async fn one_object_does_not_hide_another() {
        let cluster = cluster();
        cluster.update(|s| {
            for (group, version, plural, kind) in [
                ("", "v1", "services", "Service"),
                ("apps", "v1", "deployments", "Deployment"),
                ("networking.k8s.io", "v1", "ingresses", "Ingress"),
                ("gateway.networking.k8s.io", "v1", "httproutes", "HTTPRoute"),
            ] {
                s.served
                    .push(ServedResource::readable(group, version, plural, kind, true));
            }
        });
        let service = |name: &str| {
            json!({"apiVersion": "v1", "kind": "Service", "metadata": {"name": name},
                "spec": {"type": "LoadBalancer", "selector": {"app": "web"},
                    "ports": [{"port": 443, "protocol": "TCP"}]}})
        };
        let pods = |name: &str| {
            json!({"apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": name},
                "spec": {"selector": {"matchLabels": {"app": name}},
                    "template": {"metadata": {"labels": {"app": name}},
                        "spec": {"containers": [{"name": "a", "image": "a:1",
                            "ports": [{"containerPort": 80, "hostPort": 80}]}]}}}})
        };
        let ingress = |name: &str, middlewares: &str| {
            json!({"apiVersion": "networking.k8s.io/v1", "kind": "Ingress",
                "metadata": {"name": name, "annotations":
                    {"traefik.ingress.kubernetes.io/router.middlewares": middlewares}},
                "spec": {"rules": [{"host": "a.test", "http": {"paths": [{"path": format!("/{name}"),
                    "pathType": "Prefix", "backend": {"service": {"name": "web",
                        "port": {"number": 80}}}}]}}]}})
        };
        let route = |second: &Value| {
            let rule = |filters: &Value| json!({"filters": filters, "backendRefs": [{"name": "web", "port": 80}]});
            let first = password();
            json!({"apiVersion": "gateway.networking.k8s.io/v1", "kind": "HTTPRoute",
                "metadata": {"name": "r"},
                "spec": {"hostnames": ["b.test"], "rules": [rule(&first), rule(second)]}})
        };
        let limit = "auth-password@kubernetescrd";
        let held = [
            service("s"),
            pods("p"),
            ingress("one", limit),
            ingress("two", limit),
            route(&password()),
        ];
        for mut object in held {
            object["metadata"]["namespace"] = json!("shop");
            object["metadata"]["resourceVersion"] = json!("4");
            cluster.update(|s| s.dynamic.push(serde_json::from_value(object).unwrap()));
        }
        let edit = |group: &str, plural: &str, mut object: Value| {
            object["metadata"]["labels"] = json!({"team": "a"});
            json!({"op": "edit", "resource": resource(group, "v1", plural),
                "name": object["metadata"]["name"], "yaml": object.to_string(),
                "generated": true})
        };
        let create = |object: Value| json!({"op": "create", "object": object});
        for (changes, expected) in [
            (
                json!([edit("", "services", service("s")), create(service("new"))]),
                "opensPort",
            ),
            (
                json!([edit("apps", "deployments", pods("p")), create(pods("new"))]),
                "opensPort",
            ),
            (
                json!([
                    edit("networking.k8s.io", "ingresses", ingress("one", limit)),
                    edit("networking.k8s.io", "ingresses", ingress("two", ""))
                ]),
                "opensAccess",
            ),
            (
                json!([edit(
                    "gateway.networking.k8s.io",
                    "httproutes",
                    route(&json!([]))
                )]),
                "opensAccess",
            ),
        ] {
            let asked = decision(&cluster, &changes).await;
            assert!(reasons(&asked).contains(&expected), "{changes}: {asked}");
        }
    }

    /// The filter of a route whose controller asks for a password.
    fn password() -> Value {
        json!([{"type": "ExtensionRef", "extensionRef":
            {"group": "traefik.io", "kind": "Middleware", "name": "password"}}])
    }

    /// The policy that keeps other projects out shuts nobody off in a project that is new.
    #[tokio::test]
    async fn a_new_project_is_made_at_once() {
        let cluster = cluster_with_platform();
        let body = json!({"changes": [{"op": "createProject", "displayName": "Bakery"}]});
        let (status, made) = send(
            &app(&cluster),
            "POST",
            "/api/v1/projects/bakery/plan",
            Some(&body),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{made}");
        assert_eq!(made["decision"]["answer"], "apply", "{made}");
    }

    /// The plan is only an answer: nothing is written before the apply.
    #[tokio::test]
    async fn a_plan_that_applies_at_once_still_writes_nothing() {
        let cluster = cluster();
        let change = json!([{"op": "scale", "workload": web(), "replicas": 3}]);
        assert_eq!(decision(&cluster, &change).await["answer"], "apply");
        assert_eq!(cluster.inspect(|s| s.writes.len()), Some(0));
    }
}
