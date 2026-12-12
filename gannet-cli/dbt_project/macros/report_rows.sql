{% macro report_rows(
    days_back=7,
    invocations_per_test=720,
    last_invocation=false,
    invocation_id=none,
    invocation_max_time=none
) %}
    {% if last_invocation or invocation_id or invocation_max_time %}
        {% do gannet_cli.log_rows(
            "get_test_last_invocation",
            gannet_cli.get_test_last_invocation(
                invocation_id=invocation_id, invocation_max_time=invocation_max_time
            ),
        ) %}
    {% endif %}
    {% do gannet_cli.log_rows("target_type", target.type) %}
    {% do gannet_cli.log_rows("warehouse_id", gannet_cli.adapter_unique_id()) %}
    {% do gannet_cli.log_rows("get_latest_invocation", gannet_cli.get_latest_invocation()) %}
    {% do gannet_cli.log_rows(
        "get_test_results",
        gannet_cli.get_test_results(
            days_back=days_back,
            invocations_per_test=invocations_per_test,
            disable_passed_test_metrics=false,
            skip_test_result_rows=false,
        ),
    ) %}
    {% do gannet_cli.log_rows("get_tests", gannet_cli.get_tests()) %}
    {% do gannet_cli.log_rows("get_singular_tests", gannet_cli.get_singular_tests()) %}
    {% do gannet_cli.log_rows(
        "get_source_freshness_results",
        gannet_cli.get_source_freshness_results(
            days_back=days_back, invocations_per_test=invocations_per_test
        ),
    ) %}
    {% do gannet_cli.log_rows("get_seeds", gannet_cli.get_seeds()) %}
    {% do gannet_cli.log_rows("get_snapshots", gannet_cli.get_snapshots()) %}
    {% do gannet_cli.log_rows("get_models", gannet_cli.get_models(exclude_gannet=true)) %}
    {% do gannet_cli.log_rows("get_sources", gannet_cli.get_sources()) %}
    {% do gannet_cli.log_rows("get_columns", gannet_cli.get_columns()) %}
    {% do gannet_cli.log_rows("get_exposures", gannet_cli.get_exposures()) %}
    {% do gannet_cli.log_rows(
        "get_models_runs",
        gannet_cli.get_models_runs(days_back=days_back, exclude_gannet=true),
    ) %}
    {% do gannet_cli.log_rows(
        "get_dbt_models_test_coverage", gannet_cli.get_dbt_models_test_coverage()
    ) %}
    {% do gannet_cli.log_rows(
        "get_nodes_depends_on_nodes",
        gannet_cli.get_nodes_depends_on_nodes(exclude_gannet=true),
    ) %}
    {% do gannet_cli.log_rows(
        "get_models_latest_invocations_data",
        gannet_cli.get_models_latest_invocations_data(),
    ) %}
    {% do gannet_cli.log_rows(
        "get_models_latest_invocation", gannet_cli.get_models_latest_invocation()
    ) %}
{% endmacro %}

{% macro log_rows(name, rows) %}
    {% if rows is not none %}
        {% do gannet.gn_log(
            "--GANNET-ROWS-START--" ~ name ~ "--" ~ tojson(rows) ~ "--GANNET-ROWS-END--"
        ) %}
    {% endif %}
{% endmacro %}
